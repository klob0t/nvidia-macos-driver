//! Stage BSDF closures through Function-stack allocas to eliminate differing structural sources
//! in logical SPIR-V pointer phis.

use std::borrow::Cow;

/// Scans for `bsdf_alloc_maybe_emission` blocks where a pointer phi merges a Function-stack
/// alloca (%sheen.i/%coat.i) with a Private closure array pointer (%sd->closures), stages both
/// through the stack alloca, and inserts a conditional struct copy back at the end of BSDF setup.
pub fn stage_bsdf_allocas_owned(mut ll: String) -> String {
    if !ll.contains("bsdf_alloc_maybe_emission") {
        return ll;
    }

    let mut modified = false;

    // Pattern 1: SheenBsdf
    if ll.contains("SheenBsdf") && ll.contains("%sheen.i") {
        if let Some(rewritten) = rewrite_closure_staging(
            &ll,
            "SheenBsdf",
            "%sheen.i",
            "sheen_staged",
            96,
        ) {
            ll = rewritten;
            modified = true;
        }
    }

    // Pattern 2: MicrofacetBsdf (Coat)
    if ll.contains("MicrofacetBsdf") && ll.contains("%coat.i") {
        if let Some(rewritten) = rewrite_closure_staging(
            &ll,
            "MicrofacetBsdf",
            "%coat.i",
            "coat_staged",
            96,
        ) {
            ll = rewritten;
            modified = true;
        }
    }

    if modified && !ll.contains("@llvm.memcpy.p0.p0.i64") {
        ll.push_str("\ndeclare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)\n");
    }

    ll
}

pub fn stage_bsdf_allocas(ll: &str) -> Cow<'_, str> {
    if !ll.contains("bsdf_alloc_maybe_emission") {
        Cow::Borrowed(ll)
    } else {
        Cow::Owned(stage_bsdf_allocas_owned(ll.to_string()))
    }
}

fn block_label(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    if trimmed.starts_with('%') || trimmed.starts_with(';') {
        return None;
    }
    let (lbl, _) = trimmed.split_once(':')?;
    Some(lbl.trim())
}

fn is_token_boundary(c: char) -> bool {
    !c.is_ascii_alphanumeric() && c != '_' && c != '.'
}

fn is_token_in_line(line: &str, token: &str) -> bool {
    let mut rest = line;
    while let Some(pos) = rest.find(token) {
        let before = &rest[..pos];
        let after = &rest[pos + token.len()..];
        let left_ok = before.chars().last().map_or(true, is_token_boundary);
        let right_ok = after.chars().next().map_or(true, is_token_boundary);
        if left_ok && right_ok {
            return true;
        }
        rest = after;
    }
    false
}

fn replace_token(line: &str, old_tok: &str, new_tok: &str) -> String {
    let mut result = String::with_capacity(line.len() + 16);
    let mut rest = line;
    while let Some(pos) = rest.find(old_tok) {
        let before = &rest[..pos];
        let after = &rest[pos + old_tok.len()..];
        let left_ok = before.chars().last().map_or(true, is_token_boundary);
        let right_ok = after.chars().next().map_or(true, is_token_boundary);
        if left_ok && right_ok {
            result.push_str(before);
            result.push_str(new_tok);
            rest = after;
        } else {
            result.push_str(&rest[..pos + old_tok.len()]);
            rest = after;
        }
    }
    result.push_str(rest);
    result
}

struct ParsedPhi<'a> {
    var_name: &'a str,
    stack_pred: &'a str,
    alloc_ptr: &'a str,
    alloc_pred: &'a str,
    null_pred: &'a str,
}

fn parse_staging_phi<'a>(line: &'a str, alloca_name: &str) -> Option<ParsedPhi<'a>> {
    let (lhs, rhs) = line.split_once(" = phi ptr ")?;
    let var_name = lhs.trim();

    let mut arms: Vec<(&'a str, &'a str)> = Vec::new();
    let mut rest = rhs;
    while let Some(start) = rest.find('[') {
        let end = rest.find(']')?;
        let inside = &rest[start + 1..end];
        let (val, pred) = inside.split_once(',')?;
        arms.push((val.trim(), pred.trim()));
        rest = &rest[end + 1..];
    }

    if arms.len() != 3 {
        return None;
    }

    let mut stack_pred = None;
    let mut alloc_ptr = None;
    let mut alloc_pred = None;
    let mut null_pred = None;

    for (val, pred) in arms {
        let pred_clean = pred.strip_prefix('%').unwrap_or(pred);
        if val == alloca_name {
            stack_pred = Some(pred_clean);
        } else if val == "null" {
            null_pred = Some(pred_clean);
        } else {
            alloc_ptr = Some(val);
            alloc_pred = Some(pred_clean);
        }
    }

    Some(ParsedPhi {
        var_name,
        stack_pred: stack_pred?,
        alloc_ptr: alloc_ptr?,
        alloc_pred: alloc_pred?,
        null_pred: null_pred?,
    })
}

fn rewrite_closure_staging(
    ll: &str,
    bsdf_ty: &str,
    alloca_name: &str,
    prefix: &str,
    size_bytes: usize,
) -> Option<String> {
    let lines: Vec<&str> = ll.lines().collect();

    // 1. Locate emission block
    let mut emission_idx = None;
    for (idx, &line) in lines.iter().enumerate() {
        if let Some(lbl) = block_label(line) {
            if lbl.contains("bsdf_alloc_maybe_emission") && lbl.contains(bsdf_ty) {
                emission_idx = Some(idx);
                break;
            }
        }
    }
    let emission_idx = emission_idx?;
    let emission_label = block_label(lines[emission_idx])?.to_string();

    // 2. Parse phi in emission block
    let mut phi_info = None;
    let mut phi_line_idx = None;
    for idx in (emission_idx + 1)..lines.len() {
        let line = lines[idx];
        if block_label(line).is_some() {
            break;
        }
        if line.trim().starts_with('%') && line.contains("= phi ptr ") {
            if line.contains(alloca_name) && line.contains("null") {
                if let Some(p) = parse_staging_phi(line, alloca_name) {
                    phi_info = Some(p);
                    phi_line_idx = Some(idx);
                    break;
                }
            }
        }
    }
    let phi = phi_info?;
    let phi_line_idx = phi_line_idx?;
    let var_name = phi.var_name.to_string();

    // 3. Find null test in emission block
    let mut null_test_idx = None;
    let mut null_cond_name = None;
    let mut is_eq = true;
    for idx in (phi_line_idx + 1)..lines.len() {
        let line = lines[idx];
        if block_label(line).is_some() {
            break;
        }
        let trimmed = line.trim();
        if trimmed.starts_with('%') && (trimmed.contains("icmp eq ptr ") || trimmed.contains("icmp ne ptr ")) {
            if is_token_in_line(line, &var_name) && line.contains("null") {
                let eq = trimmed.contains("icmp eq ptr ");
                if let Some((cond_var, _)) = trimmed.split_once('=') {
                    null_cond_name = Some(cond_var.trim().to_string());
                    is_eq = eq;
                    null_test_idx = Some(idx);
                    break;
                }
            }
        }
    }
    let null_test_idx = null_test_idx?;
    let null_cond = null_cond_name?;

    // 4. Find branch following null test
    let mut branch_idx = None;
    let mut null_target = None;
    let mut non_null_target = None;
    for idx in (null_test_idx + 1)..lines.len() {
        let line = lines[idx];
        if block_label(line).is_some() {
            break;
        }
        let trimmed = line.trim();
        if trimmed.starts_with("br i1 ") && trimmed.contains(&null_cond) {
            let parts: Vec<&str> = trimmed.split(',').collect();
            if parts.len() == 3 {
                let t1 = parts[1].trim().strip_prefix("label %")?.trim();
                let t2 = parts[2].trim().strip_prefix("label %")?.trim();
                if is_eq {
                    null_target = Some(t1.to_string());
                    non_null_target = Some(t2.to_string());
                } else {
                    non_null_target = Some(t1.to_string());
                    null_target = Some(t2.to_string());
                }
                branch_idx = Some(idx);
                break;
            }
        }
    }
    let _ = branch_idx?;
    let null_target = null_target?;
    let _non_null_target = non_null_target?;

    // 5. Find enclosing function boundaries and null_target line index
    let mut func_start = 0;
    for i in (0..=emission_idx).rev() {
        if lines[i].trim().starts_with("define ") {
            func_start = i;
            break;
        }
    }
    let dominating_sd = find_dominating_sd(&lines, func_start);
    if dominating_sd.is_none() {
        eprintln!(
            "staging_alloca: %sd dominating copy_block not found for {}, falling back to v2",
            prefix
        );
    }
    let mut func_end = lines.len();
    for i in emission_idx..lines.len() {
        if lines[i].trim() == "}" {
            func_end = i;
            break;
        }
    }

    let mut null_target_idx = None;
    for i in emission_idx..func_end {
        if let Some(lbl) = block_label(lines[i]) {
            if lbl == null_target {
                null_target_idx = Some(i);
                break;
            }
        }
    }
    let null_target_idx = null_target_idx?;

    // Safety check #4:
    // a) Exactly one icmp instruction referencing var_name in the enclosing function
    let mut icmp_count = 0;
    for i in func_start..func_end {
        let line = lines[i];
        if (line.contains("icmp eq ") || line.contains("icmp ne ") || line.contains("icmp "))
            && is_token_in_line(line, &var_name)
        {
            icmp_count += 1;
        }
    }
    if icmp_count != 1 {
        return None;
    }

    // b) var_name must not be used before emission_idx
    for i in func_start..emission_idx {
        if is_token_in_line(lines[i], &var_name) {
            return None;
        }
    }

    // c) var_name must not be used on or after null_target_idx
    for i in null_target_idx..func_end {
        if is_token_in_line(lines[i], &var_name) {
            return None;
        }
    }

    // 6. Find exit block (closure_layering_weight) between emission_idx and null_target_idx
    let mut exit_block_name = None;
    let mut exit_block_idx = None;
    for i in emission_idx..null_target_idx {
        if let Some(lbl) = block_label(lines[i]) {
            if lbl.contains("closure_layering_weight") {
                exit_block_name = Some(lbl.to_string());
                exit_block_idx = Some(i);
                break;
            }
        }
    }
    let exit_block_name = exit_block_name?;
    let exit_block_idx = exit_block_idx?;

    // Check exit_block branches to null_target
    let mut exit_branches_to_null_target = false;
    for i in (exit_block_idx + 1)..lines.len() {
        let line = lines[i];
        if block_label(line).is_some() {
            break;
        }
        let trimmed = line.trim();
        if let Some(tgt) = trimmed.strip_prefix("br label %") {
            if tgt.trim() == null_target {
                exit_branches_to_null_target = true;
                break;
            }
        }
    }
    if !exit_branches_to_null_target {
        return None;
    }

    // 7. Perform the rewrite
    let cont_block = format!("{prefix}.cont");
    let copy_block = format!("{prefix}.copy");
    let alloc_pred_label = phi.alloc_pred.to_string();
    let alloc_ptr = phi.alloc_ptr.to_string();
    let stack_pred = phi.stack_pred.to_string();
    let null_pred = phi.null_pred.to_string();

    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 32);

    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let lbl = block_label(line);

        // Predecessor block: insert alloc_ok before branch to emission_label
        if let Some(l) = lbl {
            if l == alloc_pred_label {
                out.push(line.to_string());
                i += 1;
                while i < lines.len() {
                    let cur = lines[i];
                    if let Some(_cur_lbl) = block_label(cur) {
                        break;
                    }
                    let trimmed = cur.trim();
                    if trimmed.starts_with("br label %") && trimmed.contains(&emission_label) {
                        out.push(format!("  %{prefix}.alloc_ok = icmp ne ptr {alloc_ptr}, null"));
                        out.push(cur.to_string());
                        i += 1;
                        break;
                    }
                    out.push(cur.to_string());
                    i += 1;
                }
                continue;
            }
        }

        // Emission block
        if i == emission_idx {
            out.push(line.to_string());
            i += 1;
            while i < lines.len() {
                let cur = lines[i];
                if block_label(cur).is_some() {
                    break;
                }
                if i == phi_line_idx {
                    out.push(format!(
                        "  %{prefix}.allocated = phi i1 [ true, %{stack_pred} ], [ %{prefix}.alloc_ok, %{alloc_pred_label} ], [ false, %{null_pred} ]"
                    ));
                    if dominating_sd.is_some() {
                        out.push(format!(
                            "  %{prefix}.needs_copy = phi i1 [ false, %{stack_pred} ], [ %{prefix}.alloc_ok, %{alloc_pred_label} ], [ false, %{null_pred} ]"
                        ));
                    } else {
                        out.push(format!(
                            "  %{prefix}.dst = phi ptr [ null, %{stack_pred} ], [ {alloc_ptr}, %{alloc_pred_label} ], [ null, %{null_pred} ]"
                        ));
                    }
                    i += 1;
                    continue;
                }
                if i == null_test_idx {
                    if is_eq {
                        out.push(format!("  {null_cond} = xor i1 %{prefix}.allocated, true"));
                    } else {
                        out.push(format!("  {null_cond} = select i1 %{prefix}.allocated, i1 true, i1 false"));
                    }
                    i += 1;
                    continue;
                }
                out.push(cur.to_string());
                i += 1;
            }
            continue;
        }

        // Non-null region: replace var_name with alloca_name
        if i > emission_idx && i < null_target_idx {
            if i == exit_block_idx {
                out.push(line.to_string());
                i += 1;
                while i < lines.len() {
                    let cur = lines[i];
                    if block_label(cur).is_some() {
                        break;
                    }
                    let trimmed = cur.trim();
                    if let Some(tgt) = trimmed.strip_prefix("br label %") {
                        if tgt.trim() == null_target {
                            if let Some(sd) = dominating_sd {
                                let cond_name = format!("%{prefix}.needs_copy");
                                out.push(format!("  br i1 {cond_name}, label %{copy_block}, label %{cont_block}"));
                                out.push(format!("{copy_block}:"));
                                out.push(format!("  %{prefix}.num_closure_ptr = getelementptr inbounds %struct.ShaderData, ptr {sd}, i64 0, i32 8"));
                                out.push(format!("  %{prefix}.num_closure = load i32, ptr %{prefix}.num_closure_ptr, align 16"));
                                out.push(format!("  %{prefix}.dst_idx = add nsw i32 %{prefix}.num_closure, -1"));
                                out.push(format!("  %{prefix}.dst_idx64 = sext i32 %{prefix}.dst_idx to i64"));
                                out.push(format!("  %{prefix}.dst_ptr = getelementptr inbounds %struct.ShaderData, ptr {sd}, i64 0, i32 27, i64 %{prefix}.dst_idx64"));
                                out.push(format!("  call void @llvm.memcpy.p0.p0.i64(ptr %{prefix}.dst_ptr, ptr {alloca_name}, i64 {size_bytes}, i1 false)"));
                                out.push(format!("  br label %{cont_block}"));
                                out.push(format!("{cont_block}:"));
                                out.push(format!("  br label %{null_target}"));
                            } else {
                                let cond_name = format!("%{prefix}.do_copy");
                                let dst_phi_name = format!("%{prefix}.dst");
                                out.push(format!("  {cond_name} = icmp ne ptr {dst_phi_name}, null"));
                                out.push(format!("  br i1 {cond_name}, label %{copy_block}, label %{cont_block}"));
                                out.push(format!("{copy_block}:"));
                                out.push(format!("  call void @llvm.memcpy.p0.p0.i64(ptr {dst_phi_name}, ptr {alloca_name}, i64 {size_bytes}, i1 false)"));
                                out.push(format!("  br label %{cont_block}"));
                                out.push(format!("{cont_block}:"));
                                out.push(format!("  br label %{null_target}"));
                            }
                            i += 1;
                            break;
                        }
                    }
                    out.push(replace_token(cur, &var_name, alloca_name));
                    i += 1;
                }
                continue;
            }

            out.push(replace_token(line, &var_name, alloca_name));
            i += 1;
            continue;
        }

        // Null target block: update phi incoming edge from exit_block to cont_block
        if i == null_target_idx {
            out.push(line.to_string());
            i += 1;
            while i < lines.len() {
                let cur = lines[i];
                if cur.trim().starts_with('%') && cur.contains("= phi ") {
                    let updated = cur
                        .replace(&format!(", %{exit_block_name}"), &format!(", %{cont_block}"))
                        .replace(&format!(",%{exit_block_name}"), &format!(", %{cont_block}"));
                    out.push(updated);
                    i += 1;
                } else if cur.trim().is_empty() || cur.trim().starts_with(';') {
                    out.push(cur.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            continue;
        }

        out.push(line.to_string());
        i += 1;
    }

    Some(out.join("\n"))
}

fn find_dominating_sd<'a>(lines: &[&'a str], func_start: usize) -> Option<&'static str> {
    let header = lines[func_start];
    if is_token_in_line(header, "%sd") {
        return Some("%sd");
    }
    for i in (func_start + 1)..lines.len().min(func_start + 50) {
        let line = lines[i];
        if block_label(line).is_some() && i > func_start + 1 {
            break;
        }
        if line.contains("%sd =") || line.contains("%sd=") {
            return Some("%sd");
        }
    }
    None
}
