//! clang's array-initialiser loop (`arrayinit.body`): a `phi ptr` walks an `i8` array and is compared with the
//! end pointer, `icmp eq ptr %next, %end`. The emitter has no Function-storage pointer phi and compares pointers
//! only against null, so every shader containing it is refused:
//!   native emitter: pointer icmp is only supported against null: eq ptr %arrayinit.next, %arrayinit.end
//! (seen in SolidCraft 0.54.1+: fs_tri, fs_tri_all, fs_oit, fs_hl_selected, fs_hl_hover).
//!
//! The rewrite keeps the loop and swaps the pointer for an index:
//!   %cur  = phi i64 [ K0, %pre ], [ %next.idx, %body ]
//!   %cur.p = getelementptr <begin's operands, last index replaced by %cur>   ; the old `%cur` name
//!   %next.idx = add i64 %cur, 1 ; %next.p = gep ... %next.idx ; %done = icmp eq i64 %next.idx, K1
//! Fail-closed: any deviation from the measured shape leaves the module untouched.
//! NVMTL_NO_ARRAYINIT_INDEX=1 skips it.

fn uses(line: &str, name: &str) -> bool {
    let mut rest = line;
    while let Some(at) = rest.find(name) {
        let after = &rest[at + name.len()..];
        if after.chars().next().is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_' && c != '.') {
            return true;
        }
        rest = after;
    }
    false
}

/// `  %n = gep inbounds <ty>, ptr %base, i64 0, i32 7, i64 K` -> (prefix up to the last index, K)
fn split_last_const_index(rhs: &str) -> Option<(&str, i64)> {
    let rhs = rhs.strip_prefix("getelementptr inbounds ")?;
    let at = rhs.rfind(", i64 ")?;
    let k: i64 = rhs[at + ", i64 ".len()..].trim().parse().ok()?;
    Some((&rhs[..at], k))
}

fn rewrite(ll: &str) -> Option<String> {
    if !ll.contains("arrayinit.") || std::env::var_os("NVMTL_NO_ARRAYINIT_INDEX").is_some() {
        return None;
    }
    let lines: Vec<&str> = ll.lines().collect();
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    let mut changed = false;
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        // a block label that is a self-loop: `name:   ; preds = %name, %pre`
        let Some((label, _)) = l.split_once(':') else { i += 1; continue };
        if l.starts_with(' ') || !label.starts_with("arrayinit.body") { i += 1; continue }
        // body block extent
        let mut j = i + 1;
        while j < lines.len() && !lines[j].trim_start().starts_with("br ") { j += 1; }
        if j >= lines.len() { break; }
        let (b0, b1) = (i + 1, j); // phi at b0, terminator at b1
        let attempt = (|| -> Option<()> {
            // phi ptr [ %begin, %pre ], [ %next, %label ]
            let (cur, rhs) = lines[b0].trim().split_once(" = ")?;
            let list = rhs.strip_prefix("phi ptr ")?;
            let arms: Vec<(String, String)> = list.split('[').skip(1).map(|p| {
                let inner = p.split(']').next().unwrap_or("");
                let (v, lb) = inner.split_once(',').unwrap_or(("", ""));
                (v.trim().to_string(), lb.trim().trim_start_matches('%').to_string())
            }).collect();
            if arms.len() != 2 || arms[1].1 != label { return None; }
            let (begin, pre) = (&arms[0].0, &arms[0].1);
            let next = &arms[1].0;
            // terminator: br i1 %done, label %exit, label %label
            let term = lines[b1].trim();
            let (done, tail) = term.strip_prefix("br i1 ")?.split_once(", label ")?;
            let (exit, back) = tail.split_once(", label ")?;
            if back.trim() != format!("%{label}") { return None; }
            let _ = exit;
            // find %next = gep inbounds i8, ptr %cur, i64 1 and %done = icmp eq ptr %next, %end inside the body
            let mut next_at = None; let mut done_at = None; let mut end = String::new();
            for k in b0 + 1..b1 {
                let t = lines[k].trim();
                if t == format!("{next} = getelementptr inbounds i8, ptr {cur}, i64 1") { next_at = Some(k); }
                if let Some(r) = t.strip_prefix(&format!("{done} = icmp eq ptr {next}, ")) { done_at = Some(k); end = r.trim().to_string(); }
            }
            let (next_at, done_at) = (next_at?, done_at?);
            // every other use of cur/next/done/end-in-body must not exist outside the block (cur,next,done are loop-local)
            for (k, raw) in lines.iter().enumerate() {
                let inside = k >= b0 && k <= b1;
                if !inside && (uses(raw, cur) || uses(raw, next) || uses(raw, done)) { return None; }
            }
            // begin / end geps: same operands except the last constant index, i8 elements
            let find_def = |name: &str| lines[..i].iter().rev().find_map(|r| {
                let (n, rhs) = r.trim().split_once(" = ")?; (n == name).then(|| rhs.to_string())
            });
            let b_rhs = find_def(begin)?; let e_rhs = find_def(&end)?;
            let (bp, k0) = split_last_const_index(&b_rhs)?;
            let (ep, k1) = split_last_const_index(&e_rhs)?;
            if bp != ep || k1 <= k0 || k1 - k0 > 4096 { return None; }
            // the element behind the last index must be the i8 the loop steps over: enforce by matching the store type
            let stores_i8 = (b0 + 1..b1).any(|k| lines[k].trim().starts_with("store i8 ") && lines[k].contains(&format!("ptr {cur},")));
            if !stores_i8 { return None; }
            let idx = format!("{cur}.idx");
            let nidx = format!("{next}.idx");
            if ll.contains(&idx) || ll.contains(&nidx) { return None; }
            out[b0] = format!("  {idx} = phi i64 [ {k0}, %{pre} ], [ {nidx}, %{label} ]\n  {cur} = getelementptr inbounds {bp}, i64 {idx}");
            out[next_at] = format!("  {nidx} = add nuw nsw i64 {idx}, 1\n  {next} = getelementptr inbounds {bp}, i64 {nidx}");
            out[done_at] = format!("  {done} = icmp eq i64 {nidx}, {k1}");
            Some(())
        })();
        if attempt.is_some() { changed = true; }
        i = b1 + 1;
    }
    if !changed { return None; }
    let mut s = out.join("\n");
    s.push('\n');
    Some(s)
}

pub(crate) fn rewrite_opt(ll: &str) -> Option<String> {
    rewrite(ll)
}

pub(crate) fn lower_arrayinit_index(ll: String) -> String {
    rewrite(&ll).unwrap_or(ll)
}

#[cfg(test)]
mod tests {
    use super::*;
    const LL: &str = "define void @f() {\nentry:\n  %i = alloca %struct.T\n  %arrayinit.begin = getelementptr inbounds %struct.T, ptr %i, i64 0, i32 7, i64 0\n  %arrayinit.end = getelementptr inbounds %struct.T, ptr %i, i64 0, i32 7, i64 8\n  br label %arrayinit.body\n\narrayinit.body:                                   ; preds = %arrayinit.body, %entry\n  %arrayinit.cur = phi ptr [ %arrayinit.begin, %entry ], [ %arrayinit.next, %arrayinit.body ]\n  store i8 0, ptr %arrayinit.cur, align 1, !tbaa !37\n  %arrayinit.next = getelementptr inbounds i8, ptr %arrayinit.cur, i64 1\n  %arrayinit.done = icmp eq ptr %arrayinit.next, %arrayinit.end\n  br i1 %arrayinit.done, label %arrayinit.end14, label %arrayinit.body\n\narrayinit.end14:\n  ret void\n}\n";
    #[test]
    fn rewrites_measured_shape() {
        let out = rewrite(LL).expect("rewritten");
        assert!(!out.contains("phi ptr"), "{out}");
        assert!(out.contains("icmp eq i64 %arrayinit.next.idx, 8"), "{out}");
        assert!(out.contains("phi i64 [ 0, %entry ]"), "{out}");
    }
    #[test]
    fn refuses_other_use_of_cur() {
        let ll = LL.replace("arrayinit.end14:\n", "arrayinit.end14:\n  store i8 1, ptr %arrayinit.cur\n");
        assert!(rewrite(&ll).is_none());
    }
    #[test]
    fn refuses_non_i8_store() {
        assert!(rewrite(&LL.replace("store i8 0", "store i32 0")).is_none());
    }
    #[test]
    fn untouched_without_arrayinit() {
        assert!(rewrite("define void @f() {\nentry:\n  ret void\n}\n").is_none());
    }
}
