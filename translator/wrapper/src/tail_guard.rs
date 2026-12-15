use rspirv::binary::Assemble;
use rspirv::dr::{Block, Instruction, Module, Operand};
use rspirv::spirv::{
    BuiltIn, Decoration, ExecutionModel, MemoryAccess, Op, SelectionControl, StorageClass,
};
use std::collections::{HashMap, HashSet};

pub const TAIL_GUARD_SPEC_ID: u32 = 4;

fn idr(o: &Operand) -> Option<u32> {
    if let Operand::IdRef(v) = o {
        Some(*v)
    } else {
        None
    }
}

fn lit(o: &Operand) -> Option<u32> {
    if let Operand::LiteralBit32(v) = o {
        Some(*v)
    } else {
        None
    }
}

pub fn apply(bytes: &[u8]) -> Result<(Vec<u8>, Option<&'static str>), String> {
    if std::env::var_os("NVMTL_NO_TAIL_GUARD").is_some() {
        return Ok((bytes.to_vec(), Some("NVMTL_NO_TAIL_GUARD")));
    }
    let mut m = rspirv::dr::load_bytes(bytes).map_err(|e| e.to_string())?;
    match rewrite(&mut m) {
        Ok(()) => Ok((
            m.assemble().iter().flat_map(|w| w.to_le_bytes()).collect(),
            None,
        )),
        Err(why) => Ok((bytes.to_vec(), Some(why))),
    }
}

fn is_forbidden_op(op: Op) -> bool {
    matches!(
        op,
        Op::ControlBarrier
            | Op::MemoryBarrier
            | Op::NamedBarrierInitialize
            | Op::MemoryNamedBarrier
            | Op::GroupAsyncCopy
            | Op::GroupWaitEvents
            | Op::GroupAll
            | Op::GroupAny
            | Op::GroupBroadcast
            | Op::GroupIAdd
            | Op::GroupFAdd
            | Op::GroupFMin
            | Op::GroupUMin
            | Op::GroupSMin
            | Op::GroupFMax
            | Op::GroupUMax
            | Op::GroupSMax
            | Op::GroupNonUniformElect
            | Op::GroupNonUniformAll
            | Op::GroupNonUniformAny
            | Op::GroupNonUniformAllEqual
            | Op::GroupNonUniformBroadcast
            | Op::GroupNonUniformBroadcastFirst
            | Op::GroupNonUniformBallot
            | Op::GroupNonUniformInverseBallot
            | Op::GroupNonUniformBallotBitExtract
            | Op::GroupNonUniformBallotBitCount
            | Op::GroupNonUniformBallotFindLSB
            | Op::GroupNonUniformBallotFindMSB
            | Op::GroupNonUniformShuffle
            | Op::GroupNonUniformShuffleXor
            | Op::GroupNonUniformShuffleUp
            | Op::GroupNonUniformShuffleDown
            | Op::GroupNonUniformIAdd
            | Op::GroupNonUniformFAdd
            | Op::GroupNonUniformIMul
            | Op::GroupNonUniformFMul
            | Op::GroupNonUniformSMin
            | Op::GroupNonUniformUMin
            | Op::GroupNonUniformFMin
            | Op::GroupNonUniformSMax
            | Op::GroupNonUniformUMax
            | Op::GroupNonUniformFMax
            | Op::GroupNonUniformBitwiseAnd
            | Op::GroupNonUniformBitwiseOr
            | Op::GroupNonUniformBitwiseXor
            | Op::GroupNonUniformLogicalAnd
            | Op::GroupNonUniformLogicalOr
            | Op::GroupNonUniformLogicalXor
            | Op::GroupNonUniformQuadBroadcast
            | Op::GroupNonUniformQuadSwap
            | Op::GroupNonUniformPartitionNV
            | Op::SubgroupBallotKHR
            | Op::SubgroupFirstInvocationKHR
            | Op::SubgroupAllKHR
            | Op::SubgroupAnyKHR
            | Op::SubgroupAllEqualKHR
            | Op::SubgroupReadInvocationKHR
    )
}

fn is_forbidden_builtin(b: BuiltIn) -> bool {
    matches!(
        b,
        BuiltIn::WorkgroupSize
            | BuiltIn::LocalInvocationId
            | BuiltIn::LocalInvocationIndex
            | BuiltIn::WorkgroupId
            | BuiltIn::NumWorkgroups
            | BuiltIn::SubgroupSize
            | BuiltIn::NumSubgroups
            | BuiltIn::SubgroupId
            | BuiltIn::SubgroupLocalInvocationId
            | BuiltIn::SubgroupEqMask
            | BuiltIn::SubgroupGeMask
            | BuiltIn::SubgroupGtMask
            | BuiltIn::SubgroupLeMask
            | BuiltIn::SubgroupLtMask
    )
}

fn is_pure_op(op: Op) -> bool {
    matches!(
        op,
        Op::AccessChain
            | Op::InBoundsAccessChain
            | Op::CopyObject
            | Op::CompositeConstruct
            | Op::CompositeExtract
            | Op::CompositeInsert
            | Op::VectorShuffle
            | Op::UConvert
            | Op::SConvert
            | Op::FConvert
            | Op::Bitcast
            | Op::IAdd
            | Op::ISub
            | Op::IMul
            | Op::UDiv
            | Op::SDiv
            | Op::UMod
            | Op::SRem
            | Op::SMod
            | Op::ShiftRightLogical
            | Op::ShiftRightArithmetic
            | Op::ShiftLeftLogical
            | Op::BitwiseOr
            | Op::BitwiseXor
            | Op::BitwiseAnd
            | Op::Not
            | Op::IEqual
            | Op::INotEqual
            | Op::UGreaterThan
            | Op::UGreaterThanEqual
            | Op::ULessThan
            | Op::ULessThanEqual
            | Op::LogicalAnd
            | Op::LogicalOr
            | Op::LogicalNot
            | Op::Select
            | Op::Phi
    )
}

fn is_u32_type(defs: &HashMap<u32, Instruction>, ty: u32) -> bool {
    defs.get(&ty).is_some_and(|i| {
        i.class.opcode == Op::TypeInt
            && i.operands == [Operand::LiteralBit32(32), Operand::LiteralBit32(0)]
    })
}

fn is_v3u_type(defs: &HashMap<u32, Instruction>, ty: u32) -> bool {
    defs.get(&ty).is_some_and(|i| {
        i.class.opcode == Op::TypeVector
            && i.operands.len() == 2
            && idr(&i.operands[0]).is_some_and(|elem| is_u32_type(defs, elem))
            && i.operands[1] == Operand::LiteralBit32(3)
    })
}

fn rewrite(m: &mut Module) -> Result<(), &'static str> {
    // 1. Single GLCompute entry point with non-empty blocks and void return type.
    if m.entry_points.len() != 1 {
        return Err("not a single entry point");
    }
    if m.entry_points[0].operands.first() != Some(&Operand::ExecutionModel(ExecutionModel::GLCompute))
    {
        return Err("not a GLCompute module");
    }
    let entry_fn_id = m.entry_points[0]
        .operands
        .get(1)
        .and_then(idr)
        .ok_or("missing entry point function id")?;

    let defs: HashMap<u32, Instruction> = m
        .types_global_values
        .iter()
        .filter_map(|i| i.result_id.map(|n| (n, i.clone())))
        .collect();

    let entry_fn_idx = m
        .functions
        .iter()
        .position(|f| f.def_id() == Some(entry_fn_id))
        .ok_or("entry function not found")?;
    {
        let ef = &m.functions[entry_fn_idx];
        if ef.blocks.is_empty() {
            return Err("entry function has no blocks");
        }
        let ret_ty = ef
            .def
            .as_ref()
            .and_then(|d| d.result_type)
            .ok_or("entry function has no return type")?;
        if defs.get(&ret_ty).map(|i| i.class.opcode) != Some(Op::TypeVoid) {
            return Err("entry function does not return void");
        }
        if ef.blocks[0]
            .label
            .as_ref()
            .and_then(|l| l.result_id)
            .is_none()
        {
            return Err("entry block has no label");
        }
    }

    // 2. Annotations: WorkgroupSize, SpecIds, BuiltIns, Block, MemberDecorate Offset.
    let mut spec_of: HashMap<u32, u32> = HashMap::new();
    let mut wg_size_id: Option<u32> = None;
    let mut gid_var_id: Option<u32> = None;
    let mut forbidden_ids: HashSet<u32> = HashSet::new();
    let mut block_structs: HashSet<u32> = HashSet::new();
    let mut member_offsets: HashMap<(u32, u32), u32> = HashMap::new();

    for a in &m.annotations {
        match a.class.opcode {
            Op::Decorate => {
                let Some(t) = a.operands.first().and_then(idr) else {
                    continue;
                };
                match (a.operands.get(1), a.operands.get(2)) {
                    (Some(Operand::Decoration(Decoration::SpecId)), Some(Operand::LiteralBit32(v))) => {
                        spec_of.insert(t, *v);
                        if *v <= 2 {
                            forbidden_ids.insert(t);
                        }
                    }
                    (Some(Operand::Decoration(Decoration::BuiltIn)), Some(Operand::BuiltIn(b))) => {
                        if *b == BuiltIn::WorkgroupSize {
                            wg_size_id = Some(t);
                        }
                        if *b == BuiltIn::GlobalInvocationId {
                            if gid_var_id.is_some() && gid_var_id != Some(t) {
                                return Err("multiple GlobalInvocationId builtins");
                            }
                            gid_var_id = Some(t);
                        }
                        if is_forbidden_builtin(*b) {
                            forbidden_ids.insert(t);
                        }
                    }
                    (Some(Operand::Decoration(Decoration::Block)), _) => {
                        block_structs.insert(t);
                    }
                    _ => {}
                }
            }
            Op::MemberDecorate => {
                if let (
                    Some(st),
                    Some(member),
                    Some(Operand::Decoration(Decoration::Offset)),
                    Some(off),
                ) = (
                    a.operands.first().and_then(idr),
                    a.operands.get(1).and_then(lit),
                    a.operands.get(2),
                    a.operands.get(3).and_then(lit),
                ) {
                    member_offsets.insert((st, member), off);
                }
            }
            _ => {}
        }
    }

    if spec_of.values().any(|&v| v == TAIL_GUARD_SPEC_ID) {
        return Err("SpecId 4 already taken");
    }

    let wg_id = wg_size_id.ok_or("no WorkgroupSize builtin")?;
    let wg_inst = defs.get(&wg_id).ok_or("WorkgroupSize target not global")?;
    if wg_inst.class.opcode != Op::SpecConstantComposite {
        return Err("WorkgroupSize is not a SpecConstantComposite");
    }
    let wg_comps: Vec<u32> = wg_inst.operands.iter().filter_map(idr).collect();
    if wg_comps.len() != 3 {
        return Err("WorkgroupSize is not 3 components");
    }
    let v3u_ty = wg_inst.result_type.ok_or("WorkgroupSize has no type")?;
    if !is_v3u_type(&defs, v3u_ty) {
        return Err("WorkgroupSize type is not v3u");
    }
    let u32_ty = idr(&defs[&v3u_ty].operands[0]).ok_or("v3u missing element type")?;
    for (d, c) in wg_comps.iter().enumerate() {
        if spec_of.get(c) != Some(&(d as u32)) {
            return Err("WorkgroupSize components are not SpecIds 0/1/2");
        }
        let ci = defs.get(c).ok_or("WorkgroupSize component not global")?;
        if ci.result_type != Some(u32_ty) {
            return Err("WorkgroupSize component is not u32");
        }
    }

    // 3. Forbidden opcodes & Workgroup variables anywhere in the module.
    let mut global_var_sc: HashMap<u32, StorageClass> = HashMap::new();
    let mut pc_vars: Vec<u32> = Vec::new();
    for i in &m.types_global_values {
        if i.class.opcode == Op::Variable {
            let Some(Operand::StorageClass(sc)) = i.operands.first() else {
                continue;
            };
            if *sc == StorageClass::Workgroup {
                return Err("module uses Workgroup storage class");
            }
            if let Some(id) = i.result_id {
                global_var_sc.insert(id, *sc);
                if *sc == StorageClass::PushConstant {
                    pc_vars.push(id);
                }
            }
        }
    }

    for f in &m.functions {
        for b in &f.blocks {
            for i in &b.instructions {
                if is_forbidden_op(i.class.opcode) {
                    return Err("module uses barrier or group/subgroup op");
                }
                if i.class.opcode == Op::Variable
                    && i.operands.first() == Some(&Operand::StorageClass(StorageClass::Workgroup))
                {
                    return Err("function uses Workgroup storage class");
                }
            }
        }
    }

    // 4. PushConstant compatibility.
    if pc_vars.len() > 1 {
        return Err("multiple PushConstant variables");
    }
    let existing_pc_var = if let Some(&pc_var) = pc_vars.first() {
        let var_inst = defs.get(&pc_var).ok_or("missing PushConstant var")?;
        let ptr_ty = var_inst
            .result_type
            .ok_or("PushConstant var missing type")?;
        let ptr_inst = defs.get(&ptr_ty).ok_or("missing PushConstant pointer type")?;
        if ptr_inst.class.opcode != Op::TypePointer
            || ptr_inst.operands.first() != Some(&Operand::StorageClass(StorageClass::PushConstant))
        {
            return Err("PushConstant var type is not PushConstant pointer");
        }
        let st_ty = ptr_inst
            .operands
            .get(1)
            .and_then(idr)
            .ok_or("PushConstant pointer missing pointee")?;
        let st_inst = defs.get(&st_ty).ok_or("missing PushConstant struct type")?;
        if st_inst.class.opcode != Op::TypeStruct || !block_structs.contains(&st_ty) {
            return Err("PushConstant pointee is not a Block struct");
        }
        if st_inst.operands.len() < 6 {
            return Err("PushConstant struct has fewer than 6 members");
        }
        for idx in 0..6u32 {
            let m_ty = st_inst
                .operands
                .get(idx as usize)
                .and_then(idr)
                .ok_or("PushConstant member missing type")?;
            if !is_u32_type(&defs, m_ty) {
                return Err("PushConstant member 0..6 is not u32");
            }
            if member_offsets.get(&(st_ty, idx)) != Some(&(idx * 4)) {
                return Err("PushConstant member offset mismatch");
            }
        }
        Some(pc_var)
    } else {
        None
    };

    // 5. Typed Operand::IdRef SSA backward liveness across ALL functions.
    let mut ptr_base: HashMap<u32, u32> = HashMap::new();
    for f in &m.functions {
        for b in &f.blocks {
            for i in &b.instructions {
                if matches!(
                    i.class.opcode,
                    Op::AccessChain | Op::InBoundsAccessChain | Op::CopyObject
                ) {
                    if let (Some(rid), Some(base)) =
                        (i.result_id, i.operands.first().and_then(idr))
                    {
                        ptr_base.insert(rid, base);
                    }
                }
            }
        }
    }

    let is_pure_load_ptr = |mut p: u32| -> bool {
        for _ in 0..64 {
            if let Some(&sc) = global_var_sc.get(&p) {
                return matches!(sc, StorageClass::Input | StorageClass::PushConstant);
            }
            if let Some(&next_p) = ptr_base.get(&p) {
                p = next_p;
            } else {
                return false;
            }
        }
        false
    };

    let mut pure_defs: HashMap<u32, Vec<u32>> = HashMap::new();
    for i in &m.types_global_values {
        if matches!(
            i.class.opcode,
            Op::SpecConstantComposite | Op::SpecConstantOp
        ) {
            if let Some(rid) = i.result_id {
                pure_defs.insert(rid, i.operands.iter().filter_map(idr).collect());
            }
        }
    }

    let mut live: HashSet<u32> = HashSet::new();
    let mut worklist: Vec<u32> = Vec::new();

    for f in &m.functions {
        for b in &f.blocks {
            for i in &b.instructions {
                if matches!(
                    i.class.opcode,
                    Op::Label
                        | Op::Variable
                        | Op::Function
                        | Op::FunctionParameter
                        | Op::FunctionEnd
                ) {
                    continue;
                }
                let is_pure = if i.class.opcode == Op::Load {
                    let is_volatile = i.operands.get(1).is_some_and(|o| {
                        matches!(o, Operand::MemoryAccess(ma) if ma.contains(MemoryAccess::VOLATILE))
                    });
                    !is_volatile
                        && i.operands
                            .first()
                            .and_then(idr)
                            .is_some_and(&is_pure_load_ptr)
                } else {
                    is_pure_op(i.class.opcode)
                };

                if is_pure {
                    if let Some(rid) = i.result_id {
                        pure_defs.insert(rid, i.operands.iter().filter_map(idr).collect());
                    } else {
                        for op_id in i.operands.iter().filter_map(idr) {
                            if live.insert(op_id) {
                                worklist.push(op_id);
                            }
                        }
                    }
                } else {
                    for op_id in i.operands.iter().filter_map(idr) {
                        if live.insert(op_id) {
                            worklist.push(op_id);
                        }
                    }
                }
            }
        }
    }

    while let Some(v) = worklist.pop() {
        if let Some(deps) = pure_defs.get(&v) {
            for &d in deps {
                if live.insert(d) {
                    worklist.push(d);
                }
            }
        }
    }

    if forbidden_ids.iter().any(|id| live.contains(id)) {
        return Err("module has live use of forbidden SpecId or BuiltIn");
    }

    // 6. GlobalInvocationId variable verification.
    let existing_gid_var = if let Some(gid_v) = gid_var_id {
        let vi = defs.get(&gid_v).ok_or("GlobalInvocationId not global")?;
        if vi.class.opcode != Op::Variable
            || vi.operands.first() != Some(&Operand::StorageClass(StorageClass::Input))
        {
            return Err("GlobalInvocationId is not an Input variable");
        }
        let ptr_ty = vi.result_type.ok_or("GlobalInvocationId missing type")?;
        let pi = defs
            .get(&ptr_ty)
            .ok_or("GlobalInvocationId pointer type missing")?;
        if pi.class.opcode != Op::TypePointer
            || pi.operands.first() != Some(&Operand::StorageClass(StorageClass::Input))
            || !pi
                .operands
                .get(1)
                .and_then(idr)
                .is_some_and(|pt| is_v3u_type(&defs, pt))
        {
            return Err("GlobalInvocationId pointee is not v3u");
        }
        Some(gid_v)
    } else {
        None
    };

    // --- Rewrite ---
    let mut next = m.header.as_ref().ok_or("no header")?.bound;
    let mut fresh = || {
        let n = next;
        next += 1;
        n
    };
    let mut globals: Vec<Instruction> = Vec::new();
    let mut annotations: Vec<Instruction> = Vec::new();

    let find_global = |existing: &[Instruction],
                       added: &[Instruction],
                       op: Op,
                       pred: &dyn Fn(&Instruction) -> bool|
     -> Option<u32> {
        existing
            .iter()
            .chain(added.iter())
            .find(|i| i.class.opcode == op && pred(i))
            .and_then(|i| i.result_id)
    };

    let bool_ty = match find_global(&m.types_global_values, &globals, Op::TypeBool, &|_| true) {
        Some(t) => t,
        None => {
            let t = fresh();
            globals.push(Instruction::new(Op::TypeBool, None, Some(t), vec![]));
            t
        }
    };

    let ptr_pc_u32 = match find_global(
        &m.types_global_values,
        &globals,
        Op::TypePointer,
        &|i| {
            i.operands
                == [
                    Operand::StorageClass(StorageClass::PushConstant),
                    Operand::IdRef(u32_ty),
                ]
        },
    ) {
        Some(t) => t,
        None => {
            let t = fresh();
            globals.push(Instruction::new(
                Op::TypePointer,
                None,
                Some(t),
                vec![
                    Operand::StorageClass(StorageClass::PushConstant),
                    Operand::IdRef(u32_ty),
                ],
            ));
            t
        }
    };

    let pc_var = match existing_pc_var {
        Some(v) => v,
        None => {
            let st_ty = fresh();
            globals.push(Instruction::new(
                Op::TypeStruct,
                None,
                Some(st_ty),
                vec![Operand::IdRef(u32_ty); 12],
            ));
            annotations.push(Instruction::new(
                Op::Decorate,
                None,
                None,
                vec![
                    Operand::IdRef(st_ty),
                    Operand::Decoration(Decoration::Block),
                ],
            ));
            for idx in 0..12u32 {
                annotations.push(Instruction::new(
                    Op::MemberDecorate,
                    None,
                    None,
                    vec![
                        Operand::IdRef(st_ty),
                        Operand::LiteralBit32(idx),
                        Operand::Decoration(Decoration::Offset),
                        Operand::LiteralBit32(idx * 4),
                    ],
                ));
            }
            let ptr_st = fresh();
            globals.push(Instruction::new(
                Op::TypePointer,
                None,
                Some(ptr_st),
                vec![
                    Operand::StorageClass(StorageClass::PushConstant),
                    Operand::IdRef(st_ty),
                ],
            ));
            let v = fresh();
            globals.push(Instruction::new(
                Op::Variable,
                Some(ptr_st),
                Some(v),
                vec![Operand::StorageClass(StorageClass::PushConstant)],
            ));
            v
        }
    };

    let gid_var = match existing_gid_var {
        Some(v) => v,
        None => {
            let ptr_in_v3u = match find_global(
                &m.types_global_values,
                &globals,
                Op::TypePointer,
                &|i| {
                    i.operands
                        == [
                            Operand::StorageClass(StorageClass::Input),
                            Operand::IdRef(v3u_ty),
                        ]
                },
            ) {
                Some(t) => t,
                None => {
                    let t = fresh();
                    globals.push(Instruction::new(
                        Op::TypePointer,
                        None,
                        Some(t),
                        vec![
                            Operand::StorageClass(StorageClass::Input),
                            Operand::IdRef(v3u_ty),
                        ],
                    ));
                    t
                }
            };
            let v = fresh();
            globals.push(Instruction::new(
                Op::Variable,
                Some(ptr_in_v3u),
                Some(v),
                vec![Operand::StorageClass(StorageClass::Input)],
            ));
            annotations.push(Instruction::new(
                Op::Decorate,
                None,
                None,
                vec![
                    Operand::IdRef(v),
                    Operand::Decoration(Decoration::BuiltIn),
                    Operand::BuiltIn(BuiltIn::GlobalInvocationId),
                ],
            ));
            v
        }
    };

    let mut const_u32 = |val: u32| -> u32 {
        if let Some(c) = find_global(&m.types_global_values, &globals, Op::Constant, &|i| {
            i.result_type == Some(u32_ty) && i.operands == [Operand::LiteralBit32(val)]
        }) {
            return c;
        }
        let c = fresh();
        globals.push(Instruction::new(
            Op::Constant,
            Some(u32_ty),
            Some(c),
            vec![Operand::LiteralBit32(val)],
        ));
        c
    };

    let c_idx = [
        const_u32(0),
        const_u32(1),
        const_u32(2),
        const_u32(3),
        const_u32(4),
        const_u32(5),
    ];
    let c_sign_bit = const_u32(0x8000_0000);

    let tg_en = fresh();
    globals.push(Instruction::new(
        Op::SpecConstantTrue,
        Some(bool_ty),
        Some(tg_en),
        vec![],
    ));
    annotations.push(Instruction::new(
        Op::Decorate,
        None,
        None,
        vec![
            Operand::IdRef(tg_en),
            Operand::Decoration(Decoration::SpecId),
            Operand::LiteralBit32(TAIL_GUARD_SPEC_ID),
        ],
    ));

    // Emit entry-block guard and CFG split.
    let ret_label = fresh();
    let body_label = fresh();
    let ef = &mut m.functions[entry_fn_idx];
    let orig_entry_label = ef.blocks[0].label.as_ref().unwrap().result_id.unwrap();

    let old_insts = std::mem::take(&mut ef.blocks[0].instructions);
    let split_pos = old_insts
        .iter()
        .take_while(|i| i.class.opcode == Op::Variable)
        .count();
    let mut entry_insts = old_insts[..split_pos].to_vec();
    let body_insts = old_insts[split_pos..].to_vec();

    let mut pc_vals = [0u32; 6];
    for i in 0..6 {
        let ptr_i = fresh();
        let val_i = fresh();
        entry_insts.push(Instruction::new(
            Op::AccessChain,
            Some(ptr_pc_u32),
            Some(ptr_i),
            vec![Operand::IdRef(pc_var), Operand::IdRef(c_idx[i])],
        ));
        entry_insts.push(Instruction::new(
            Op::Load,
            Some(u32_ty),
            Some(val_i),
            vec![Operand::IdRef(ptr_i)],
        ));
        pc_vals[i] = val_i;
    }

    let sign_masked = fresh();
    let is_direct = fresh();
    entry_insts.push(Instruction::new(
        Op::BitwiseAnd,
        Some(u32_ty),
        Some(sign_masked),
        vec![Operand::IdRef(pc_vals[0]), Operand::IdRef(c_sign_bit)],
    ));
    entry_insts.push(Instruction::new(
        Op::IEqual,
        Some(bool_ty),
        Some(is_direct),
        vec![Operand::IdRef(sign_masked), Operand::IdRef(c_idx[0])],
    ));

    let gid_val = fresh();
    entry_insts.push(Instruction::new(
        Op::Load,
        Some(v3u_ty),
        Some(gid_val),
        vec![Operand::IdRef(gid_var)],
    ));

    let mut oob_d = [0u32; 3];
    for d in 0..3 {
        let comp = fresh();
        let abs = fresh();
        let cmp = fresh();
        entry_insts.push(Instruction::new(
            Op::CompositeExtract,
            Some(u32_ty),
            Some(comp),
            vec![Operand::IdRef(gid_val), Operand::LiteralBit32(d as u32)],
        ));
        entry_insts.push(Instruction::new(
            Op::IAdd,
            Some(u32_ty),
            Some(abs),
            vec![Operand::IdRef(comp), Operand::IdRef(pc_vals[3 + d])],
        ));
        entry_insts.push(Instruction::new(
            Op::UGreaterThanEqual,
            Some(bool_ty),
            Some(cmp),
            vec![Operand::IdRef(abs), Operand::IdRef(pc_vals[d])],
        ));
        oob_d[d] = cmp;
    }

    let oob_xy = fresh();
    let any_oob = fresh();
    let dir_oob = fresh();
    let oob = fresh();
    entry_insts.push(Instruction::new(
        Op::LogicalOr,
        Some(bool_ty),
        Some(oob_xy),
        vec![Operand::IdRef(oob_d[0]), Operand::IdRef(oob_d[1])],
    ));
    entry_insts.push(Instruction::new(
        Op::LogicalOr,
        Some(bool_ty),
        Some(any_oob),
        vec![Operand::IdRef(oob_xy), Operand::IdRef(oob_d[2])],
    ));
    entry_insts.push(Instruction::new(
        Op::LogicalAnd,
        Some(bool_ty),
        Some(dir_oob),
        vec![Operand::IdRef(is_direct), Operand::IdRef(any_oob)],
    ));
    entry_insts.push(Instruction::new(
        Op::LogicalAnd,
        Some(bool_ty),
        Some(oob),
        vec![Operand::IdRef(tg_en), Operand::IdRef(dir_oob)],
    ));
    entry_insts.push(Instruction::new(
        Op::SelectionMerge,
        None,
        None,
        vec![
            Operand::IdRef(body_label),
            Operand::SelectionControl(SelectionControl::NONE),
        ],
    ));
    entry_insts.push(Instruction::new(
        Op::BranchConditional,
        None,
        None,
        vec![
            Operand::IdRef(oob),
            Operand::IdRef(ret_label),
            Operand::IdRef(body_label),
        ],
    ));

    ef.blocks[0].instructions = entry_insts;

    let ret_block = Block {
        label: Some(Instruction::new(Op::Label, None, Some(ret_label), vec![])),
        instructions: vec![Instruction::new(Op::Return, None, None, vec![])],
    };
    let body_block = Block {
        label: Some(Instruction::new(Op::Label, None, Some(body_label), vec![])),
        instructions: body_insts,
    };
    ef.blocks.insert(1, ret_block);
    ef.blocks.insert(2, body_block);

    for b in &mut ef.blocks {
        for i in &mut b.instructions {
            if i.class.opcode == Op::Phi {
                for k in (1..i.operands.len()).step_by(2) {
                    if i.operands[k] == Operand::IdRef(orig_entry_label) {
                        i.operands[k] = Operand::IdRef(body_label);
                    }
                }
            }
        }
    }

    m.types_global_values.extend(globals);
    m.annotations.extend(annotations);

    for var_id in [gid_var, pc_var] {
        let already = m.entry_points[0]
            .operands
            .iter()
            .skip(3)
            .any(|o| *o == Operand::IdRef(var_id));
        if !already {
            m.entry_points[0].operands.push(Operand::IdRef(var_id));
        }
    }

    m.header.as_mut().unwrap().bound = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use spirv_tools::{assembler::Assembler, val::Validator};
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn assemble(src: &str) -> Vec<u8> {
        spirv_tools::assembler::create(Some(spirv_tools::TargetEnv::Vulkan_1_2))
            .assemble(src, Default::default())
            .expect("fixture must assemble")
            .as_bytes()
            .to_vec()
    }

    fn validate(b: &[u8], scalar: bool) {
        let w: Vec<u32> = b
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        let mut opts = spirv_tools::val::ValidatorOptions::default();
        opts.scalar_block_layout = scalar;
        spirv_tools::val::create(Some(spirv_tools::TargetEnv::Vulkan_1_2))
            .validate(&w, Some(opts))
            .expect("module must validate");
    }

    fn has_spec_id(b: &[u8], sid: u32) -> bool {
        let m = rspirv::dr::load_bytes(b).unwrap();
        m.annotations.iter().any(|a| {
            a.class.opcode == Op::Decorate
                && a.operands.get(1) == Some(&Operand::Decoration(Decoration::SpecId))
                && a.operands.get(2) == Some(&Operand::LiteralBit32(sid))
        })
    }

    const ELIGIBLE_NO_PC: &str = r#"
OpCapability Shader
OpMemoryModel Logical GLSL450
OpEntryPoint GLCompute %main "main" %gid
OpExecutionMode %main LocalSize 1 1 1
OpDecorate %sx SpecId 0
OpDecorate %sy SpecId 1
OpDecorate %sz SpecId 2
OpDecorate %wg BuiltIn WorkgroupSize
OpDecorate %gid BuiltIn GlobalInvocationId
%void = OpTypeVoid
%fn = OpTypeFunction %void
%uint = OpTypeInt 32 0
%v3 = OpTypeVector %uint 3
%pv3 = OpTypePointer Input %v3
%sx = OpSpecConstant %uint 64
%sy = OpSpecConstant %uint 1
%sz = OpSpecConstant %uint 1
%wg = OpSpecConstantComposite %v3 %sx %sy %sz
%gid = OpVariable %pv3 Input
%main = OpFunction %void None %fn
%entry = OpLabel
%g = OpLoad %v3 %gid
OpReturn
OpFunctionEnd
"#;

    const ELIGIBLE_WITH_PC_AND_PHI: &str = r#"
OpCapability Shader
OpMemoryModel Logical GLSL450
OpEntryPoint GLCompute %main "main" %gid %pc
OpExecutionMode %main LocalSize 1 1 1
OpDecorate %sx SpecId 0
OpDecorate %sy SpecId 1
OpDecorate %sz SpecId 2
OpDecorate %wg BuiltIn WorkgroupSize
OpDecorate %gid BuiltIn GlobalInvocationId
OpDecorate %pc_struct Block
OpMemberDecorate %pc_struct 0 Offset 0
OpMemberDecorate %pc_struct 1 Offset 4
OpMemberDecorate %pc_struct 2 Offset 8
OpMemberDecorate %pc_struct 3 Offset 12
OpMemberDecorate %pc_struct 4 Offset 16
OpMemberDecorate %pc_struct 5 Offset 20
OpMemberDecorate %pc_struct 6 Offset 24
OpMemberDecorate %pc_struct 7 Offset 28
OpMemberDecorate %pc_struct 8 Offset 32
OpMemberDecorate %pc_struct 9 Offset 36
OpMemberDecorate %pc_struct 10 Offset 40
OpMemberDecorate %pc_struct 11 Offset 44
%void = OpTypeVoid
%fn = OpTypeFunction %void
%uint = OpTypeInt 32 0
%v3 = OpTypeVector %uint 3
%pv3 = OpTypePointer Input %v3
%pfn_u = OpTypePointer Function %uint
%pc_struct = OpTypeStruct %uint %uint %uint %uint %uint %uint %uint %uint %uint %uint %uint %uint
%ppc = OpTypePointer PushConstant %pc_struct
%c0 = OpConstant %uint 0
%sx = OpSpecConstant %uint 64
%sy = OpSpecConstant %uint 1
%sz = OpSpecConstant %uint 1
%wg = OpSpecConstantComposite %v3 %sx %sy %sz
%gid = OpVariable %pv3 Input
%pc = OpVariable %ppc PushConstant
%main = OpFunction %void None %fn
%entry = OpLabel
%local_var = OpVariable %pfn_u Function
%g = OpLoad %v3 %gid
%gx = OpCompositeExtract %uint %g 0
OpBranch %merge
%merge = OpLabel
%phi = OpPhi %uint %gx %entry
OpStore %local_var %phi
OpReturn
OpFunctionEnd
"#;

    #[test]
    fn eligible_without_push_constant_synthesizes_pc_and_validates() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let inp = assemble(ELIGIBLE_NO_PC);
        validate(&inp, false);
        let (out, why) = apply(&inp).unwrap();
        assert_eq!(why, None);
        assert!(has_spec_id(&out, TAIL_GUARD_SPEC_ID));
        let m = rspirv::dr::load_bytes(&out).unwrap();
        assert!(m
            .types_global_values
            .iter()
            .any(|i| i.class.opcode == Op::SpecConstantTrue));
        let pc_var = m
            .types_global_values
            .iter()
            .find(|i| {
                i.class.opcode == Op::Variable
                    && i.operands.first() == Some(&Operand::StorageClass(StorageClass::PushConstant))
            })
            .and_then(|i| i.result_id)
            .expect("PushConstant synthesized");
        assert!(m.entry_points[0]
            .operands
            .iter()
            .skip(3)
            .any(|o| *o == Operand::IdRef(pc_var)));
        validate(&out, false);
    }

    #[test]
    fn eligible_with_pc_fn_var_and_entry_phi_rewrites_cleanly() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let inp = assemble(ELIGIBLE_WITH_PC_AND_PHI);
        validate(&inp, false);
        let (out, why) = apply(&inp).unwrap();
        assert_eq!(why, None);
        assert!(has_spec_id(&out, TAIL_GUARD_SPEC_ID));
        validate(&out, false);
    }

    #[test]
    fn dead_cycles_preamble_survives_full_lowering_chain() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let src = r#"
OpCapability Shader
OpCapability GroupNonUniform
OpMemoryModel Logical GLSL450
OpEntryPoint GLCompute %main "main" %gid %lid %lidx %wid %slid %pc %ssbo
OpExecutionMode %main LocalSize 1 1 1
OpDecorate %sx SpecId 0
OpDecorate %sy SpecId 1
OpDecorate %sz SpecId 2
OpDecorate %wg BuiltIn WorkgroupSize
OpDecorate %gid BuiltIn GlobalInvocationId
OpDecorate %lid BuiltIn LocalInvocationId
OpDecorate %lidx BuiltIn LocalInvocationIndex
OpDecorate %wid BuiltIn WorkgroupId
OpDecorate %slid BuiltIn SubgroupLocalInvocationId
OpDecorate %pc_struct Block
OpMemberDecorate %pc_struct 0 Offset 0
OpMemberDecorate %pc_struct 1 Offset 4
OpMemberDecorate %pc_struct 2 Offset 8
OpMemberDecorate %pc_struct 3 Offset 12
OpMemberDecorate %pc_struct 4 Offset 16
OpMemberDecorate %pc_struct 5 Offset 20
OpMemberDecorate %pc_struct 6 Offset 24
OpMemberDecorate %pc_struct 7 Offset 28
OpMemberDecorate %pc_struct 8 Offset 32
OpMemberDecorate %pc_struct 9 Offset 36
OpMemberDecorate %pc_struct 10 Offset 40
OpMemberDecorate %pc_struct 11 Offset 44
OpDecorate %arr ArrayStride 4
OpDecorate %ssbo_struct Block
OpMemberDecorate %ssbo_struct 0 Offset 0
OpDecorate %ssbo DescriptorSet 0
OpDecorate %ssbo Binding 0
%void = OpTypeVoid
%fn = OpTypeFunction %void
%uint = OpTypeInt 32 0
%v3 = OpTypeVector %uint 3
%pv3 = OpTypePointer Input %v3
%pu = OpTypePointer Input %uint
%pc_struct = OpTypeStruct %uint %uint %uint %uint %uint %uint %uint %uint %uint %uint %uint %uint
%ppc = OpTypePointer PushConstant %pc_struct
%arr = OpTypeRuntimeArray %uint
%ssbo_struct = OpTypeStruct %arr
%pssb = OpTypePointer StorageBuffer %ssbo_struct
%pssb_u = OpTypePointer StorageBuffer %uint
%c0 = OpConstant %uint 0
%sx = OpSpecConstant %uint 64
%sy = OpSpecConstant %uint 1
%sz = OpSpecConstant %uint 1
%wg = OpSpecConstantComposite %v3 %sx %sy %sz
%gid = OpVariable %pv3 Input
%lid = OpVariable %pv3 Input
%lidx = OpVariable %pu Input
%wid = OpVariable %pv3 Input
%slid = OpVariable %pu Input
%pc = OpVariable %ppc PushConstant
%ssbo = OpVariable %pssb StorageBuffer
%main = OpFunction %void None %fn
%entry = OpLabel
%dead_lid = OpLoad %v3 %lid
%dead_lidx = OpLoad %uint %lidx
%dead_wid = OpLoad %v3 %wid
%dead_slid = OpLoad %uint %slid
%dead_math = OpIAdd %uint %sx %dead_lidx
%g = OpLoad %v3 %gid
%gx = OpCompositeExtract %uint %g 0
%dst = OpAccessChain %pssb_u %ssbo %c0 %gx
OpStore %dst %gx
OpReturn
OpFunctionEnd
"#;
        let inp = assemble(src);
        validate(&inp, false);
        let lowered = crate::buffer_addresses::lower(&inp).expect("lower");
        let ubo = crate::table_ubo::convert(&lowered).expect("table_ubo");
        let (g2, _) = crate::g2_inline::apply(&ubo, 0).expect("g2_inline");
        let (ag, _) = crate::align_guard::guard(&g2, false).expect("align_guard");
        let rebased = match crate::storage_offset::rebase(&ag).expect("storage_offset") {
            Some((b, _)) => b,
            None => ag,
        };
        assert!(has_spec_id(&rebased, TAIL_GUARD_SPEC_ID));
        assert!(has_spec_id(&rebased, crate::linearize::LINEARIZE_SPEC_ID));
        validate(&rebased, true);
    }

    fn assert_rejected(src: &str, label: &str) {
        let inp = assemble(src);
        let (out, why) = apply(&inp).unwrap();
        assert_eq!(out, inp, "{label} must stay untouched");
        assert!(why.is_some(), "{label} must report a rejection reason");
        assert!(!has_spec_id(&out, TAIL_GUARD_SPEC_ID), "{label} must not gain SpecId 4");
    }

    #[test]
    fn negative_cases_are_rejected_and_untouched() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // ControlBarrier
        assert_rejected(
            &ELIGIBLE_NO_PC.replace(
                "%g = OpLoad %v3 %gid\nOpReturn",
                "%c2 = OpConstant %uint 2\n%c264 = OpConstant %uint 264\n%g = OpLoad %v3 %gid\nOpControlBarrier %c2 %c2 %c264\nOpReturn",
            )
            .replace("%c2 = OpConstant %uint 2\n%c264 = OpConstant %uint 264\n%g = OpLoad %v3 %gid", "%g = OpLoad %v3 %gid")
            .replace("%sx = OpSpecConstant %uint 64", "%c2 = OpConstant %uint 2\n%c264 = OpConstant %uint 264\n%sx = OpSpecConstant %uint 64"),
            "ControlBarrier",
        );

        // MemoryBarrier
        assert_rejected(
            &ELIGIBLE_NO_PC
                .replace("%sx = OpSpecConstant %uint 64", "%c2 = OpConstant %uint 2\n%c264 = OpConstant %uint 264\n%sx = OpSpecConstant %uint 64")
                .replace("OpReturn", "OpMemoryBarrier %c2 %c264\nOpReturn"),
            "MemoryBarrier",
        );

        // GroupNonUniformElect
        assert_rejected(
            r#"
OpCapability Shader
OpCapability GroupNonUniform
OpMemoryModel Logical GLSL450
OpEntryPoint GLCompute %main "main" %gid
OpExecutionMode %main LocalSize 1 1 1
OpDecorate %sx SpecId 0
OpDecorate %sy SpecId 1
OpDecorate %sz SpecId 2
OpDecorate %wg BuiltIn WorkgroupSize
OpDecorate %gid BuiltIn GlobalInvocationId
%void = OpTypeVoid
%fn = OpTypeFunction %void
%bool = OpTypeBool
%uint = OpTypeInt 32 0
%v3 = OpTypeVector %uint 3
%pv3 = OpTypePointer Input %v3
%c3 = OpConstant %uint 3
%sx = OpSpecConstant %uint 64
%sy = OpSpecConstant %uint 1
%sz = OpSpecConstant %uint 1
%wg = OpSpecConstantComposite %v3 %sx %sy %sz
%gid = OpVariable %pv3 Input
%main = OpFunction %void None %fn
%entry = OpLabel
%e = OpGroupNonUniformElect %bool %c3
OpReturn
OpFunctionEnd
"#,
            "GroupNonUniformElect",
        );

        // Workgroup variable
        assert_rejected(
            &ELIGIBLE_NO_PC.replace(
                "%gid = OpVariable %pv3 Input",
                "%pwg = OpTypePointer Workgroup %uint\n%wgv = OpVariable %pwg Workgroup\n%gid = OpVariable %pv3 Input",
            ),
            "Workgroup variable",
        );

        // Live SpecId 0 (stored to function variable -> live root)
        assert_rejected(
            &ELIGIBLE_WITH_PC_AND_PHI.replace("OpStore %local_var %phi", "OpStore %local_var %sx"),
            "live SpecId 0",
        );

        // Live LocalInvocationId
        assert_rejected(
            &ELIGIBLE_WITH_PC_AND_PHI
                .replace("OpEntryPoint GLCompute %main \"main\" %gid %pc", "OpEntryPoint GLCompute %main \"main\" %gid %lid %pc")
                .replace("OpDecorate %gid BuiltIn GlobalInvocationId", "OpDecorate %gid BuiltIn GlobalInvocationId\nOpDecorate %lid BuiltIn LocalInvocationId")
                .replace("%gid = OpVariable %pv3 Input", "%gid = OpVariable %pv3 Input\n%lid = OpVariable %pv3 Input")
                .replace("%g = OpLoad %v3 %gid", "%g = OpLoad %v3 %lid"),
            "live LocalInvocationId",
        );

        // Live LocalInvocationIndex
        assert_rejected(
            &ELIGIBLE_WITH_PC_AND_PHI
                .replace("OpEntryPoint GLCompute %main \"main\" %gid %pc", "OpEntryPoint GLCompute %main \"main\" %gid %lidx %pc")
                .replace("OpDecorate %gid BuiltIn GlobalInvocationId", "OpDecorate %gid BuiltIn GlobalInvocationId\nOpDecorate %lidx BuiltIn LocalInvocationIndex")
                .replace("%pv3 = OpTypePointer Input %v3", "%pv3 = OpTypePointer Input %v3\n%pu = OpTypePointer Input %uint")
                .replace("%gid = OpVariable %pv3 Input", "%gid = OpVariable %pv3 Input\n%lidx = OpVariable %pu Input")
                .replace("OpStore %local_var %phi", "%li = OpLoad %uint %lidx\nOpStore %local_var %li"),
            "live LocalInvocationIndex",
        );

        // Live WorkgroupId
        assert_rejected(
            &ELIGIBLE_WITH_PC_AND_PHI
                .replace("OpEntryPoint GLCompute %main \"main\" %gid %pc", "OpEntryPoint GLCompute %main \"main\" %gid %wid %pc")
                .replace("OpDecorate %gid BuiltIn GlobalInvocationId", "OpDecorate %gid BuiltIn GlobalInvocationId\nOpDecorate %wid BuiltIn WorkgroupId")
                .replace("%gid = OpVariable %pv3 Input", "%gid = OpVariable %pv3 Input\n%wid = OpVariable %pv3 Input")
                .replace("%g = OpLoad %v3 %gid", "%g = OpLoad %v3 %wid"),
            "live WorkgroupId",
        );

        // Live SubgroupLocalInvocationId
        assert_rejected(
            &ELIGIBLE_WITH_PC_AND_PHI
                .replace("OpEntryPoint GLCompute %main \"main\" %gid %pc", "OpEntryPoint GLCompute %main \"main\" %gid %slid %pc")
                .replace("OpDecorate %gid BuiltIn GlobalInvocationId", "OpDecorate %gid BuiltIn GlobalInvocationId\nOpDecorate %slid BuiltIn SubgroupLocalInvocationId")
                .replace("%pv3 = OpTypePointer Input %v3", "%pv3 = OpTypePointer Input %v3\n%pu = OpTypePointer Input %uint")
                .replace("%gid = OpVariable %pv3 Input", "%gid = OpVariable %pv3 Input\n%slid = OpVariable %pu Input")
                .replace("OpStore %local_var %phi", "%sl = OpLoad %uint %slid\nOpStore %local_var %sl"),
            "live SubgroupLocalInvocationId",
        );

        // Live NumWorkgroups
        assert_rejected(
            &ELIGIBLE_WITH_PC_AND_PHI
                .replace("OpEntryPoint GLCompute %main \"main\" %gid %pc", "OpEntryPoint GLCompute %main \"main\" %gid %nwg %pc")
                .replace("OpDecorate %gid BuiltIn GlobalInvocationId", "OpDecorate %gid BuiltIn GlobalInvocationId\nOpDecorate %nwg BuiltIn NumWorkgroups")
                .replace("%gid = OpVariable %pv3 Input", "%gid = OpVariable %pv3 Input\n%nwg = OpVariable %pv3 Input")
                .replace("%g = OpLoad %v3 %gid", "%g = OpLoad %v3 %nwg"),
            "live NumWorkgroups",
        );

        // Incompatible PushConstant layout (only 4 members)
        assert_rejected(
            r#"
OpCapability Shader
OpMemoryModel Logical GLSL450
OpEntryPoint GLCompute %main "main" %gid %pc
OpExecutionMode %main LocalSize 1 1 1
OpDecorate %sx SpecId 0
OpDecorate %sy SpecId 1
OpDecorate %sz SpecId 2
OpDecorate %wg BuiltIn WorkgroupSize
OpDecorate %gid BuiltIn GlobalInvocationId
OpDecorate %pc_struct Block
OpMemberDecorate %pc_struct 0 Offset 0
OpMemberDecorate %pc_struct 1 Offset 4
OpMemberDecorate %pc_struct 2 Offset 8
OpMemberDecorate %pc_struct 3 Offset 12
%void = OpTypeVoid
%fn = OpTypeFunction %void
%uint = OpTypeInt 32 0
%v3 = OpTypeVector %uint 3
%pv3 = OpTypePointer Input %v3
%pc_struct = OpTypeStruct %uint %uint %uint %uint
%ppc = OpTypePointer PushConstant %pc_struct
%sx = OpSpecConstant %uint 64
%sy = OpSpecConstant %uint 1
%sz = OpSpecConstant %uint 1
%wg = OpSpecConstantComposite %v3 %sx %sy %sz
%gid = OpVariable %pv3 Input
%pc = OpVariable %ppc PushConstant
%main = OpFunction %void None %fn
%entry = OpLabel
%g = OpLoad %v3 %gid
OpReturn
OpFunctionEnd
"#,
            "incompatible PushConstant",
        );

        // Missing WorkgroupSize SpecIds 0/1/2
        assert_rejected(
            &ELIGIBLE_NO_PC.replace("OpDecorate %sz SpecId 2\n", ""),
            "missing SpecId 2",
        );

        // Graphics Fragment stage
        assert_rejected(
            r#"
OpCapability Shader
OpMemoryModel Logical GLSL450
OpEntryPoint Fragment %main "main"
OpExecutionMode %main OriginUpperLeft
%void = OpTypeVoid
%fn = OpTypeFunction %void
%main = OpFunction %void None %fn
%entry = OpLabel
OpReturn
OpFunctionEnd
"#,
            "Fragment stage",
        );
    }

    #[test]
    fn env_kill_switch_leaves_module_untouched() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let inp = assemble(ELIGIBLE_NO_PC);
        std::env::set_var("NVMTL_NO_TAIL_GUARD", "1");
        let (out, why) = apply(&inp).unwrap();
        std::env::remove_var("NVMTL_NO_TAIL_GUARD");
        assert_eq!(out, inp);
        assert_eq!(why, Some("NVMTL_NO_TAIL_GUARD"));
    }
}
