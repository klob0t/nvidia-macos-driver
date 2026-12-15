use super::*;
use crate::fxhash::{HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub(crate) struct ScratchFamily {
    pub(crate) global_name: String,
    pub(crate) total_bytes: u32,
    pub(crate) alloca_offsets: HashMap<(String, String), u32>,
    pub(crate) param_offsets: HashSet<(String, String)>,
    pub(crate) ret_offsets: HashSet<String>,
}

#[derive(Clone)]
struct DisjointSet {
    parent: Vec<usize>,
}

impl DisjointSet {
    fn new() -> Self {
        Self {
            parent: Vec::new(),
        }
    }

    fn ensure_node(&mut self, i: usize) {
        if i >= self.parent.len() {
            let old_len = self.parent.len();
            self.parent.extend(old_len..=i);
        }
    }

    fn find(&mut self, mut i: usize) -> usize {
        self.ensure_node(i);
        while self.parent[i] != i {
            let p = self.parent[i];
            self.parent[i] = self.parent[p];
            i = p;
        }
        i
    }

    fn union(&mut self, i: usize, j: usize) {
        self.ensure_node(i.max(j));
        let ri = self.find(i);
        let rj = self.find(j);
        if ri != rj {
            self.parent[ri] = rj;
        }
    }
}

fn get_node(
    func: &str,
    val: &str,
    node_map: &mut HashMap<(String, String), usize>,
    ds: &mut DisjointSet,
) -> usize {
    let key = (func.to_string(), val.to_string());
    if let Some(&id) = node_map.get(&key) {
        id
    } else {
        let next_id = node_map.len();
        node_map.insert(key, next_id);
        ds.ensure_node(next_id);
        next_id
    }
}

fn resolve_named<'a>(module: &'a LlModule, mut ty: &'a LlType) -> &'a LlType {
    for _ in 0..8 {
        if let LlType::Named(name) = ty {
            if let Some(target) = module.types.get(name) {
                ty = target;
                continue;
            }
        }
        break;
    }
    ty
}

fn is_byte_array_wrapper_struct(module: &LlModule, ty: &LlType) -> bool {
    if let LlType::Struct(fields) = resolve_named(module, ty) {
        if fields.len() == 1 {
            if let LlType::Array(elem, _) = resolve_named(module, &fields[0]) {
                return **elem == LlType::Int(8);
            }
        }
    }
    false
}

fn type_contains_non_private_ptr(module: &LlModule, ty: &LlType, depth: u32) -> bool {
    if depth > 16 {
        return false;
    }
    match ty {
        LlType::Named(name) => {
            if let Some(target) = module.types.get(name) {
                type_contains_non_private_ptr(module, target, depth + 1)
            } else {
                false
            }
        }
        LlType::Ptr(as_) => *as_ != 0,
        LlType::Array(elem, _) | LlType::Vector(elem, _) => {
            type_contains_non_private_ptr(module, elem, depth + 1)
        }
        LlType::Struct(fields) => {
            fields.iter().any(|f| type_contains_non_private_ptr(module, f, depth + 1))
        }
        _ => false,
    }
}

fn is_ptr0(ty: &LlType) -> bool {
    matches!(ty, LlType::Ptr(0))
}

pub(in crate::native) fn analyze_scratch_family(module: &LlModule) -> Option<ScratchFamily> {
    if std::env::var_os("NVMTL_NO_SCRATCH_LOWER").is_some() {
        return None;
    }

    let mut node_map: HashMap<(String, String), usize> = HashMap::default();
    let mut ds_alias = DisjointSet::new();

    let mut tainted_locals: HashSet<(String, String)> = HashSet::default();
    let mut allocas: HashMap<(String, String), (LlType, u64, u64)> = HashMap::default();

    for f in &module.functions {
        let is_entry = module.entry_functions.contains(&f.name)
            || module.entry_name.as_deref() == Some(&f.name);

        for (param_name, param_ty) in &f.params {
            if is_entry || !is_ptr0(resolve_named(module, param_ty)) {
                tainted_locals.insert((f.name.clone(), param_name.clone()));
            }
        }

        for inst in f.carrier_insts() {
            if inst.opcode == "alloca" {
                if let (Some(name), Some(ty)) = (&inst.result, inst.alloca_ty()) {
                    if type_contains_non_private_ptr(module, ty, 0) {
                        tainted_locals.insert((f.name.clone(), name.clone()));
                    } else if let Some((size, align)) = module.native_memcpy_type_size_align(ty) {
                        get_node(&f.name, name, &mut node_map, &mut ds_alias);
                        allocas.insert((f.name.clone(), name.clone()), (ty.clone(), size, align));
                    }
                }
            } else if let (Some(res), Some(LlType::Ptr(as_))) = (&inst.result, &inst.result_ty) {
                if *as_ != 0 {
                    tainted_locals.insert((f.name.clone(), res.clone()));
                }
            }
        }
    }

    if allocas.is_empty() {
        return None;
    }

    // Pre-register function params
    for f in &module.functions {
        for (param_name, _) in &f.params {
            get_node(&f.name, param_name, &mut node_map, &mut ds_alias);
        }
    }

    // Also register results of pointer instructions
    for f in &module.functions {
        for inst in f.carrier_insts() {
            if let Some(res) = &inst.result {
                if matches!(inst.result_ty, Some(LlType::Ptr(_))) {
                    get_node(&f.name, res, &mut node_map, &mut ds_alias);
                }
            }
        }
    }

    let mut gep_sources: Vec<(usize, LlType)> = Vec::new();
    for f in &module.functions {
        for inst in f.carrier_insts() {
            if inst.opcode == "getelementptr" {
                if let (Some(res), Some(gep)) = (&inst.result, inst.gep()) {
                    if is_ptr0(&gep.base.ty) {
                        if let LlValue::Local(base) = &gep.base.value {
                            let key_res = (f.name.clone(), res.clone());
                            let key_base = (f.name.clone(), base.clone());
                            if !tainted_locals.contains(&key_res) && !tainted_locals.contains(&key_base) {
                                let u = get_node(&f.name, res, &mut node_map, &mut ds_alias);
                                let v = get_node(&f.name, base, &mut node_map, &mut ds_alias);
                                ds_alias.union(u, v);
                                gep_sources.push((v, gep.source_ty.clone()));
                            }
                        }
                    }
                }
            } else if inst.opcode == "phi" && matches!(inst.result_ty, Some(LlType::Ptr(0))) {
                if let (Some(res), Some(values)) = (&inst.result, inst.phi_values()) {
                    let key_res = (f.name.clone(), res.clone());
                    if !tainted_locals.contains(&key_res) {
                        let u = get_node(&f.name, res, &mut node_map, &mut ds_alias);
                        for val in values {
                            if let LlValue::Local(src) = val {
                                let key_src = (f.name.clone(), src.clone());
                                if !tainted_locals.contains(&key_src) {
                                    let v = get_node(&f.name, src, &mut node_map, &mut ds_alias);
                                    ds_alias.union(u, v);
                                }
                            }
                        }
                    }
                }
            } else if inst.opcode == "select" && matches!(inst.result_ty, Some(LlType::Ptr(0))) {
                if let Some(res) = &inst.result {
                    let key_res = (f.name.clone(), res.clone());
                    if !tainted_locals.contains(&key_res) {
                        let u = get_node(&f.name, res, &mut node_map, &mut ds_alias);
                        for op in &inst.operands {
                            if let crate::native::tir::TirOperand::Value { name, ty } = op {
                                if is_ptr0(ty) {
                                    let key_op = (f.name.clone(), name.clone());
                                    if !tainted_locals.contains(&key_op) {
                                        let v = get_node(&f.name, name, &mut node_map, &mut ds_alias);
                                        ds_alias.union(u, v);
                                    }
                                }
                            }
                        }
                    }
                }
            } else if let Some((res, base)) = inst.identity_ptr_bitcast() {
                let key_res = (f.name.clone(), res.to_string());
                let key_base = (f.name.clone(), base.to_string());
                if !tainted_locals.contains(&key_res) && !tainted_locals.contains(&key_base) {
                    if matches!(inst.result_ty, Some(LlType::Ptr(0)) | None) {
                        let u = get_node(&f.name, res, &mut node_map, &mut ds_alias);
                        let v = get_node(&f.name, base, &mut node_map, &mut ds_alias);
                        ds_alias.union(u, v);
                    }
                }
            } else if inst.opcode == "icmp" {
                let ptr_locals: Vec<&str> = inst
                    .operands
                    .iter()
                    .filter_map(|op| match op {
                        crate::native::tir::TirOperand::Value { name, ty }
                            if is_ptr0(ty)
                                && !tainted_locals.contains(&(f.name.clone(), name.clone())) =>
                        {
                            Some(name.as_str())
                        }
                        _ => None,
                    })
                    .collect();
                if ptr_locals.len() >= 2 {
                    let u = get_node(&f.name, ptr_locals[0], &mut node_map, &mut ds_alias);
                    for other in &ptr_locals[1..] {
                        let v = get_node(&f.name, other, &mut node_map, &mut ds_alias);
                        ds_alias.union(u, v);
                    }
                }
            } else if let Some(call) = inst.call() {
                if !module.entry_functions.contains(&call.callee)
                    && module.entry_name.as_deref() != Some(&call.callee)
                {
                    if let Some(callee) = module.functions.iter().find(|g| g.name == call.callee) {
                        for (arg, (param_name, param_ty)) in call.args.iter().zip(callee.params.iter()) {
                            if is_ptr0(&arg.ty) && is_ptr0(resolve_named(module, param_ty)) {
                                if let LlValue::Local(arg_name) = &arg.value {
                                    let key_arg = (f.name.clone(), arg_name.clone());
                                    let key_param = (callee.name.clone(), param_name.clone());
                                    if !tainted_locals.contains(&key_arg) && !tainted_locals.contains(&key_param) {
                                        let u = get_node(&f.name, arg_name, &mut node_map, &mut ds_alias);
                                        let v = get_node(&callee.name, param_name, &mut node_map, &mut ds_alias);
                                        ds_alias.union(u, v);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(res) = &inst.result {
                        if is_ptr0(&call.ret) || matches!(inst.result_ty, Some(LlType::Ptr(0))) {
                            let key_res = (f.name.clone(), res.clone());
                            let key_ret = (call.callee.clone(), "!ret".to_string());
                            if !tainted_locals.contains(&key_res) && !tainted_locals.contains(&key_ret) {
                                let u = get_node(&f.name, res, &mut node_map, &mut ds_alias);
                                let callee_ret = get_node(&call.callee, "!ret", &mut node_map, &mut ds_alias);
                                ds_alias.union(u, callee_ret);
                            }
                        }
                    }
                }
            }
        }

        if !module.entry_functions.contains(&f.name)
            && module.entry_name.as_deref() != Some(&f.name)
            && is_ptr0(&f.ret)
        {
            for block in &f.blocks {
                if let Some(b) = &block.typed {
                    if let crate::native::tir::RetEmit::Value(tv) = &b.ret {
                        if is_ptr0(&tv.ty) {
                            if let LlValue::Local(ret_val) = &tv.value {
                                let key_val = (f.name.clone(), ret_val.clone());
                                let key_ret = (f.name.clone(), "!ret".to_string());
                                if !tainted_locals.contains(&key_val) && !tainted_locals.contains(&key_ret) {
                                    let u = get_node(&f.name, ret_val, &mut node_map, &mut ds_alias);
                                    let ret_node = get_node(&f.name, "!ret", &mut node_map, &mut ds_alias);
                                    ds_alias.union(u, ret_node);
                                }
                            }
                        }
                    } else if let crate::native::tir::TirTerminator::Ret(Some(v)) = &b.terminator {
                        if v.starts_with('%') {
                            let local_name = v.strip_prefix('%').unwrap();
                            let key_val = (f.name.clone(), local_name.to_string());
                            let key_ret = (f.name.clone(), "!ret".to_string());
                            if !tainted_locals.contains(&key_val) && !tainted_locals.contains(&key_ret) {
                                let ret_node = get_node(&f.name, "!ret", &mut node_map, &mut ds_alias);
                                let u = get_node(&f.name, local_name, &mut node_map, &mut ds_alias);
                                ds_alias.union(u, ret_node);
                            }
                        }
                    }
                }
            }
        }
    }

    // Phase A qualification check
    let mut alias_comp_allocas: HashMap<usize, Vec<((String, String), (LlType, u64, u64))>> = HashMap::default();
    for (key, info) in &allocas {
        if let Some(&node_id) = node_map.get(key) {
            let root = ds_alias.find(node_id);
            alias_comp_allocas.entry(root).or_default().push((key.clone(), info.clone()));
        }
    }

    let mut alias_comp_has_reinterpreted_struct_gep: HashSet<usize> = HashSet::default();
    for (node_id, src_ty) in &gep_sources {
        let root = ds_alias.find(*node_id);
        if matches!(resolve_named(module, src_ty), LlType::Struct(_))
            && !is_byte_array_wrapper_struct(module, src_ty)
        {
            alias_comp_has_reinterpreted_struct_gep.insert(root);
        }
    }

    let any_qualifies = alias_comp_allocas.into_iter().any(|(root, members)| {
        (members.len() > 1 && members.iter().any(|(_, (ty, _, _))| ty != &members[0].1 .0))
            || (members
                .iter()
                .any(|(_, (ty, _, _))| is_byte_array_wrapper_struct(module, ty))
                && alias_comp_has_reinterpreted_struct_gep.contains(&root))
    });

    if !any_qualifies {
        return None;
    }

    // Phase B — Transitive Ptr(0) store/load closure
    let mut ds = ds_alias.clone();

    for f in &module.functions {
        for inst in f.carrier_insts() {
            if let Some((object, ptr)) = inst.store().as_deref() {
                if is_ptr0(&object.ty) && is_ptr0(&ptr.ty) {
                    if let (LlValue::Local(val_name), LlValue::Local(ptr_name)) =
                        (&object.value, &ptr.value)
                    {
                        let key_val = (f.name.clone(), val_name.clone());
                        let key_ptr = (f.name.clone(), ptr_name.clone());
                        if !tainted_locals.contains(&key_val) && !tainted_locals.contains(&key_ptr) {
                            let u = get_node(&f.name, val_name, &mut node_map, &mut ds);
                            let v = get_node(&f.name, ptr_name, &mut node_map, &mut ds);
                            ds.union(u, v);
                        }
                    }
                }
            } else if let Some(load) = inst.load().as_deref() {
                if (is_ptr0(&load.result_ty)
                    || matches!(inst.result_ty, Some(LlType::Ptr(0))))
                    && is_ptr0(&load.ptr.ty)
                {
                    if let (Some(res), LlValue::Local(ptr_name)) = (&inst.result, &load.ptr.value) {
                        let key_res = (f.name.clone(), res.clone());
                        let key_ptr = (f.name.clone(), ptr_name.clone());
                        if !tainted_locals.contains(&key_res) && !tainted_locals.contains(&key_ptr) {
                            let u = get_node(&f.name, res, &mut node_map, &mut ds);
                            let v = get_node(&f.name, ptr_name, &mut node_map, &mut ds);
                            ds.union(u, v);
                        }
                    }
                }
            }
        }
    }

    let mut comp_allocas: HashMap<usize, Vec<((String, String), (LlType, u64, u64))>> = HashMap::default();
    for (key, info) in &allocas {
        if let Some(&node_id) = node_map.get(key) {
            let root = ds.find(node_id);
            comp_allocas.entry(root).or_default().push((key.clone(), info.clone()));
        }
    }

    let mut sorted_comps: Vec<(usize, Vec<((String, String), (LlType, u64, u64))>)> = comp_allocas.into_iter().collect();
    sorted_comps.sort_by(|a, b| {
        let a_min_key = a.1.iter().map(|(k, _)| k).min();
        let b_min_key = b.1.iter().map(|(k, _)| k).min();
        a_min_key.cmp(&b_min_key)
    });

    let mut comp_max_gep_bytes: HashMap<usize, u64> = HashMap::default();
    let mut comp_has_reinterpreted_struct_gep: HashSet<usize> = HashSet::default();
    for (node_id, src_ty) in gep_sources {
        let root = ds.find(node_id);
        let sz = module
            .native_memcpy_type_size_align(&src_ty)
            .map(|(sz, _)| sz)
            .unwrap_or(0);
        let entry = comp_max_gep_bytes.entry(root).or_default();
        if sz > *entry {
            *entry = sz;
        }
        if matches!(resolve_named(module, &src_ty), LlType::Struct(_))
            && !is_byte_array_wrapper_struct(module, &src_ty)
        {
            comp_has_reinterpreted_struct_gep.insert(root);
        }
    }

    let mut qualifying_roots: Vec<usize> = Vec::new();
    let mut all_members: Vec<((String, String), (LlType, u64, u64))> = Vec::new();

    for (root, members) in sorted_comps {
        let qualifies = (members.len() > 1
            && members.iter().any(|(_, (ty, _, _))| ty != &members[0].1 .0))
            || (members
                .iter()
                .any(|(_, (ty, _, _))| is_byte_array_wrapper_struct(module, ty))
                && comp_has_reinterpreted_struct_gep.contains(&root));
        if qualifies {
            qualifying_roots.push(root);
            for (key, (ty, size, align)) in members {
                if is_byte_array_wrapper_struct(module, &ty) {
                    let widened_size = size
                        .max(comp_max_gep_bytes.get(&root).copied().unwrap_or(size));
                    let widened_align = align.max(16);
                    all_members.push((key, (ty, widened_size, widened_align)));
                } else {
                    all_members.push((key, (ty, size, align)));
                }
            }
        }
    }

    if all_members.is_empty() {
        return None;
    }

    let primary_root = qualifying_roots[0];
    for &r in &qualifying_roots[1..] {
        ds.union(primary_root, r);
    }
    let unified_root = ds.find(primary_root);

    let entry_fn = module.entry_name.as_deref().unwrap_or("");
    all_members.sort_by(|a, b| {
        let a_is_entry = a.0 .0 == entry_fn;
        let b_is_entry = b.0 .0 == entry_fn;
        b_is_entry
            .cmp(&a_is_entry)
            .then_with(|| b.1 .1.cmp(&a.1 .1))
            .then_with(|| a.0 .0.cmp(&b.0 .0))
            .then_with(|| a.0 .1.cmp(&b.0 .1))
    });

    let mut alloca_offsets = HashMap::default();
    let mut current_offset = 16u64;
    for (key, (_ty, size, align)) in &all_members {
        let align = (*align).max(4);
        current_offset = (current_offset + align - 1) & !(align - 1);
        alloca_offsets.insert(key.clone(), current_offset as u32);
        current_offset += size;
    }
    let total_bytes = ((current_offset + 15) & !15) as u32;

    let mut param_offsets = HashSet::default();
    let mut ret_offsets = HashSet::default();
    for f in &module.functions {
        let is_entry = module.entry_functions.contains(&f.name)
            || module.entry_name.as_deref() == Some(&f.name);
        if !is_entry {
            for (param_name, param_ty) in &f.params {
                if is_ptr0(resolve_named(module, param_ty)) {
                    let key = (f.name.clone(), param_name.clone());
                    if !tainted_locals.contains(&key) {
                        if let Some(&id) = node_map.get(&key) {
                            if ds.find(id) == unified_root {
                                param_offsets.insert(key);
                            }
                        }
                    }
                }
            }
            if is_ptr0(&f.ret) {
                let ret_key = (f.name.clone(), "!ret".to_string());
                if !tainted_locals.contains(&ret_key) {
                    if let Some(&id) = node_map.get(&ret_key) {
                        if ds.find(id) == unified_root {
                            ret_offsets.insert(f.name.clone());
                        }
                    }
                }
            }
        }
    }

    Some(ScratchFamily {
        global_name: "@__scratch_private".to_string(),
        total_bytes,
        alloca_offsets,
        param_offsets,
        ret_offsets,
    })
}
