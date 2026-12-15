
fn assert_vulkan_1_2_valid(spv_bytes: &[u8]) {
    use spirv_tools::val::{create, Validator, ValidatorOptions};
    let w: Vec<u32> = spv_bytes
        .chunks_exact(4)
        .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
        .collect();
    let validator = create(Some(spirv_tools::TargetEnv::Vulkan_1_2));
    let mut options = ValidatorOptions::default();
    options.scalar_block_layout = true;
    validator
        .validate(&w, Some(options))
        .expect("Vulkan 1.2 SPIR-V validation must succeed");
}
use metal2vulkan::native::staging_alloca::stage_bsdf_allocas_owned;

const EVIDENCE_SNIPPET: &str = r#"
define internal fastcc i32 @test_closure_bsdf(ptr %sd) {
entry:
  %sheen.i = alloca [96 x i8], align 16
  br label %_ZN18MetalKernelContext10bsdf_allocEP10ShaderDataiDv3_f.exit319

_ZN18MetalKernelContext10bsdf_allocEP10ShaderDataiDv3_f.exit319: ; preds = %entry
  %retval.1.i318 = phi ptr [ null, %entry ]
  %51 = bitcast ptr %retval.1.i318 to ptr
  br label %_ZN18MetalKernelContext25bsdf_alloc_maybe_emissionINS_9SheenBsdfEEEPT_P10ShaderDataS3_jDv3_f.exit

_ZN18MetalKernelContext25bsdf_alloc_maybe_emissionINS_9SheenBsdfEEEPT_P10ShaderDataS3_jDv3_f.exit: ; preds = %_ZN18MetalKernelContext10bsdf_allocEP10ShaderDataiDv3_f.exit319, %if.end.i183, %_ZN18MetalKernelContext21closure_sample_weightEiRDv3_f.exit284
  %retval.1.i = phi ptr [ %sheen.i, %if.end.i183 ], [ %51, %_ZN18MetalKernelContext10bsdf_allocEP10ShaderDataiDv3_f.exit319 ], [ null, %_ZN18MetalKernelContext21closure_sample_weightEiRDv3_f.exit284 ]
  %tobool.i.not = icmp eq ptr %retval.1.i, null
  br i1 %tobool.i.not, label %if.end49.i, label %if.then33.i

if.then33.i:                                      ; preds = %_ZN18MetalKernelContext25bsdf_alloc_maybe_emissionINS_9SheenBsdfEEEPT_P10ShaderDataS3_jDv3_f.exit
  %N42.i = getelementptr inbounds i8, ptr %retval.1.i, i64 32
  %call43.i = call fastcc i32 @bsdf_sheen_setup(ptr nonnull %retval.1.i)
  br label %_ZN18MetalKernelContext23closure_layering_weightEDv3_fS0_.exit

_ZN18MetalKernelContext23closure_layering_weightEDv3_fS0_.exit: ; preds = %if.then33.i
  %mul.i222 = fmul fast float 1.0, 2.0
  br label %if.end49.i

if.end49.i:                                       ; preds = %_ZN18MetalKernelContext23closure_layering_weightEDv3_fS0_.exit, %_ZN18MetalKernelContext25bsdf_alloc_maybe_emissionINS_9SheenBsdfEEEPT_P10ShaderDataS3_jDv3_f.exit
  %weight.2.i = phi float [ 0.0, %_ZN18MetalKernelContext25bsdf_alloc_maybe_emissionINS_9SheenBsdfEEEPT_P10ShaderDataS3_jDv3_f.exit ], [ %mul.i222, %_ZN18MetalKernelContext23closure_layering_weightEDv3_fS0_.exit ]
  ret i32 0
}
"#;

#[test]
fn test_staging_alloca_replaces_pointer_phi_with_i1() {
    let result = stage_bsdf_allocas_owned(EVIDENCE_SNIPPET.to_string());

    // 1. Assert no pointer phi for %retval.1.i and no .dst pointer phi
    assert!(
        !result.contains("%retval.1.i = phi ptr "),
        "Expected no pointer phi for %retval.1.i in output:\n{result}"
    );
    assert!(
        !result.contains("%sheen_staged.dst = phi ptr "),
        "Expected no pointer phi for %sheen_staged.dst in output:\n{result}"
    );
    assert!(
        !result.contains(".dst = phi ptr"),
        "Expected no .dst pointer phi in output:\n{result}"
    );

    // 2. Assert i1 allocated phi exists
    assert!(
        result.contains("%sheen_staged.allocated = phi i1 "),
        "Expected i1 allocated phi in output:\n{result}"
    );

    // 3. Assert i1 needs_copy phi exists
    assert!(
        result.contains("%sheen_staged.needs_copy = phi i1 "),
        "Expected i1 needs_copy phi in output:\n{result}"
    );

    // 4. Assert alloc_ok check in predecessor block
    assert!(
        result.contains("%sheen_staged.alloc_ok = icmp ne ptr %51, null"),
        "Expected alloc_ok check in output:\n{result}"
    );

    // 5. Assert null test rewritten with xor
    assert!(
        result.contains("%tobool.i.not = xor i1 %sheen_staged.allocated, true"),
        "Expected rewritten null test in output:\n{result}"
    );

    // 6. Assert uses in non-null region replaced with stack alloca
    assert!(
        result.contains("getelementptr inbounds i8, ptr %sheen.i, i64 32"),
        "Expected getelementptr to use %sheen.i in output:\n{result}"
    );
    assert!(
        result.contains("call fastcc i32 @bsdf_sheen_setup(ptr nonnull %sheen.i)"),
        "Expected call to use %sheen.i in output:\n{result}"
    );

    // 7. Assert branch on needs_copy and copy-block with rebuilt GEP
    assert!(
        result.contains("br i1 %sheen_staged.needs_copy, label %sheen_staged.copy, label %sheen_staged.cont"),
        "Expected branch on %sheen_staged.needs_copy in output:\n{result}"
    );
    assert!(
        result.contains("%sheen_staged.num_closure_ptr = getelementptr inbounds %struct.ShaderData, ptr %sd, i64 0, i32 8"),
        "Expected num_closure_ptr GEP in output:\n{result}"
    );
    assert!(
        result.contains("%sheen_staged.num_closure = load i32, ptr %sheen_staged.num_closure_ptr, align 16"),
        "Expected num_closure load in output:\n{result}"
    );
    assert!(
        result.contains("%sheen_staged.dst_idx = add nsw i32 %sheen_staged.num_closure, -1"),
        "Expected dst_idx add in output:\n{result}"
    );
    assert!(
        result.contains("%sheen_staged.dst_idx64 = sext i32 %sheen_staged.dst_idx to i64"),
        "Expected dst_idx64 sext in output:\n{result}"
    );
    assert!(
        result.contains("%sheen_staged.dst_ptr = getelementptr inbounds %struct.ShaderData, ptr %sd, i64 0, i32 27, i64 %sheen_staged.dst_idx64"),
        "Expected dst_ptr GEP in output:\n{result}"
    );
    assert!(
        result.contains("call void @llvm.memcpy.p0.p0.i64(ptr %sheen_staged.dst_ptr, ptr %sheen.i, i64 96, i1 false)"),
        "Expected memcpy call in output:\n{result}"
    );
    assert!(
        result.contains("[ %mul.i222, %sheen_staged.cont ]"),
        "Expected phi edge to be updated to sheen_staged.cont in output:\n{result}"
    );
}

#[test]
fn test_staging_alloca_rebuilds_destination_gep_in_copy_block() {
    let result = stage_bsdf_allocas_owned(EVIDENCE_SNIPPET.to_string());

    assert!(result.contains("sheen_staged.copy:"));
    assert!(result.contains("%sheen_staged.num_closure_ptr = getelementptr inbounds %struct.ShaderData, ptr %sd, i64 0, i32 8"));
    assert!(result.contains("%sheen_staged.dst_ptr = getelementptr inbounds %struct.ShaderData, ptr %sd, i64 0, i32 27, i64 %sheen_staged.dst_idx64"));
    assert!(!result.contains("%sheen_staged.dst = phi ptr"));
}

#[test]
fn test_staging_alloca_safety_check_illegal_use_leaves_unchanged() {
    // Add an illegal use of %retval.1.i in if.end49.i (at/after null target)
    let bad_snippet = EVIDENCE_SNIPPET.replace(
        "ret i32 0",
        "%bad_use = load i8, ptr %retval.1.i\n  ret i32 0",
    );

    let result = stage_bsdf_allocas_owned(bad_snippet.clone());

    // Assert phi failing safety check is left completely unchanged
    assert_eq!(
        result, bad_snippet,
        "Expected snippet with illegal use to be left completely unchanged"
    );
    assert!(result.contains("%retval.1.i = phi ptr "));
    assert!(!result.contains("%sheen_staged.allocated = phi i1 "));
}

#[test]
fn test_staging_alloca_safety_check_multiple_null_tests_leaves_unchanged() {
    // Add a second icmp on %retval.1.i
    let bad_snippet = EVIDENCE_SNIPPET.replace(
        "%call43.i = call fastcc i32 @bsdf_sheen_setup(ptr nonnull %retval.1.i)",
        "%cmp2 = icmp eq ptr %retval.1.i, null\n  %call43.i = call fastcc i32 @bsdf_sheen_setup(ptr nonnull %retval.1.i)",
    );

    let result = stage_bsdf_allocas_owned(bad_snippet.clone());

    assert_eq!(
        result, bad_snippet,
        "Expected snippet with multiple null tests to be left completely unchanged"
    );
    assert!(result.contains("%retval.1.i = phi ptr "));
    assert!(!result.contains("%sheen_staged.allocated = phi i1 "));
}


#[test]
fn test_scratch_family_consumer_lowering() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.Foo = type { [96 x i8] }
%struct.Bar = type { [64 x i8] }

define internal fastcc i32 @helper(ptr %p, i32 %mode) {
entry:
  %is_null = icmp eq ptr %p, null
  br i1 %is_null, label %exit, label %work

work:
  %fld = getelementptr inbounds i8, ptr %p, i64 16
  store i32 42, ptr %fld, align 4
  %loaded = load i32, ptr %fld, align 4
  %as_int = ptrtoint ptr %p to i64
  %cmp_order = icmp ugt ptr %fld, %p
  br label %exit

exit:
  ret i32 0
}

define void @test_kernel(ptr addrspace(1) %out) {
entry:
  %a = alloca %struct.Foo, align 16
  %b = alloca %struct.Bar, align 16
  %cond = icmp eq ptr addrspace(1) %out, null
  %chosen = select i1 %cond, ptr %a, ptr %b
  %res = call fastcc i32 @helper(ptr %chosen, i32 1)
  ret void
}

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1))* @test_kernel, !2, !3}
!2 = !{}
!3 = !{!4}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"out"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("translation must succeed with lowered scratch family consumers");

    assert_vulkan_1_2_valid(&spv);
    let disasm = metal2vulkan::disassemble(&spv).expect("disassembly must succeed");
    assert!(disasm.contains("__scratch_private"), "must declare @__scratch_private");
}

#[test]
fn test_scratch_family_icmp_ret_determinism_and_offset() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.A = type { [32 x i8] }
%struct.B = type { [48 x i8] }
%struct.C = type { [16 x i8] }

define internal fastcc ptr @produce_ptr(ptr %in_p) {
entry:
  %local_c = alloca %struct.C, align 8
  %cmp = icmp eq ptr %in_p, %local_c
  %chosen = select i1 %cmp, ptr %in_p, ptr %local_c
  ret ptr %chosen
}

define void @test_kernel_multi(ptr addrspace(1) %out) {
entry:
  %a = alloca %struct.A, align 16
  %b = alloca %struct.B, align 4
  %cmp = icmp eq ptr %a, %b
  %p = select i1 %cmp, ptr %a, ptr %b
  %ret_ptr = call fastcc ptr @produce_ptr(ptr %p)
  %fld = getelementptr inbounds i8, ptr %ret_ptr, i64 8
  store i32 123, ptr %fld, align 4
  ret void
}

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1))* @test_kernel_multi, !2, !3}
!2 = !{}
!3 = !{!4}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"out"}
"#;

    let spv1 = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("translation 1 must succeed");

    // (b) Deterministic layout across repeated runs
    for _ in 0..5 {
        let spv_next = metal2vulkan::translate_native_no_retry_constructed_with_options(
            air,
            metal2vulkan::passes::Stage::Kernel,
            metal2vulkan::passes::TransformOptions::default(),
        ).expect("repeated translation must succeed");
        assert_eq!(spv1, spv_next, "translation must be byte-for-byte deterministic across runs");
    }

    assert_vulkan_1_2_valid(&spv1);
    let disasm = metal2vulkan::disassemble(&spv1).expect("disassembly must succeed");
    // (a) Pointer union via icmp and ret connects all allocas into @__scratch_private
    assert!(disasm.contains("__scratch_private"), "must declare @__scratch_private");

    // (c) Non-zero first alloca offset (>= 16)
    // (c) Non-zero first alloca offset (>= 16)
    // First alloca is offset 16, subsequent allocas at 64 and 96, total 112 bytes.
    assert!(disasm.contains("OpConstant  %2  16"), "first alloca offset must be >= 16");
    assert!(disasm.contains("OpConstant  %2  64"), "second alloca offset");
    assert!(disasm.contains("OpConstant  %2  96"), "third alloca offset");
    assert!(disasm.contains("OpConstant  %2  112"), "total scratch bytes");
}

#[test]
fn test_scratch_family_loaded_and_returned_ptr_gep_validates() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.Target = type { float, float }
%struct.Holder = type { [32 x i8], ptr, [32 x i8] }
%struct.Alt = type { [64 x i8] }

define internal fastcc ptr @helper_ret(ptr %p) #0 {
entry:
  %p_off = getelementptr inbounds i8, ptr %p, i64 16
  ret ptr %p_off
}

define void @test_kernel_gep(ptr addrspace(1) %out) {
entry:
  %holder = alloca %struct.Holder, align 16
  %target = alloca %struct.Target, align 16
  %alt = alloca %struct.Alt, align 16

  %c = icmp eq ptr addrspace(1) %out, null
  %sel = select i1 %c, ptr %holder, ptr %alt

  ; (a) store scratch pointer into ptr field, bitcast, load ptr back out, gep + load float
  %fld = getelementptr inbounds %struct.Holder, ptr %holder, i64 0, i32 1
  store ptr %target, ptr %fld, align 8
  %bc = bitcast ptr %fld to ptr
  %p = load ptr, ptr %bc, align 8
  %f_ptr = getelementptr inbounds %struct.Target, ptr %p, i64 0, i32 1
  %f_val = load float, ptr %f_ptr, align 4

  ; (b) call noinline helper returning scratch ptr, gep + store
  %ret_ptr = call fastcc ptr @helper_ret(ptr %sel)
  %st_ptr = getelementptr inbounds i8, ptr %ret_ptr, i64 8
  store float %f_val, ptr %st_ptr, align 4

  ret void
}

attributes #0 = { noinline }

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1))* @test_kernel_gep, !2, !3}
!2 = !{}
!3 = !{!4}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"out"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("translation must succeed with loaded and returned ptr gep lowering");

    assert_vulkan_1_2_valid(&spv);

    let disasm = metal2vulkan::disassemble(&spv).expect("disassembly must succeed");
    assert!(disasm.contains("__scratch_private"), "must declare @__scratch_private");
}

#[test]
fn test_scratch_family_byte_wrapper_and_inlined_leaf_param_validates() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.RawSlot = type { [32 x i8] }
%struct.FullRecord = type { <4 x float>, <4 x float>, i32, float }

define internal fastcc float @leaf_helper(ptr %rec) {
entry:
  %fld3 = getelementptr inbounds %struct.FullRecord, ptr %rec, i64 0, i32 3
  %res = load float, ptr %fld3, align 4
  ret float %res
}

define internal fastcc void @outer_helper(ptr %p, ptr addrspace(1) %out) #0 {
entry:
  %fld2 = getelementptr inbounds %struct.FullRecord, ptr %p, i64 0, i32 2
  store i32 42, ptr %fld2, align 4
  %val = call fastcc float @leaf_helper(ptr %p)
  store float %val, ptr addrspace(1) %out, align 4
  ret void
}

define void @test_kernel_byte_wrapper(ptr addrspace(1) %out) {
entry:
  %slot = alloca %struct.RawSlot, align 16
  %fld0 = getelementptr inbounds i8, ptr %slot, i64 0
  store i32 1, ptr %fld0, align 4
  %bc = bitcast ptr %slot to ptr
  call fastcc void @outer_helper(ptr %bc, ptr addrspace(1) %out)
  ret void
}

attributes #0 = { noinline }

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1))* @test_kernel_byte_wrapper, !2, !3}
!2 = !{}
!3 = !{!4}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"float", !"air.arg_name", !"out"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("translation must succeed with byte wrapper and inlined leaf parameter");

    assert_vulkan_1_2_valid(&spv);
    let disasm = metal2vulkan::disassemble(&spv).expect("disassembly must succeed");
    assert!(disasm.contains("__scratch_private"), "must declare @__scratch_private");
}

#[test]
fn test_bda_constant_addrspace_load_into_phi_validates() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.ConstParams = type { i32, float }
%struct.ArgBuf = type { ptr addrspace(2) }
%struct.LocalCtx = type { ptr addrspace(2) }

define void @test_kernel_bda_phi(ptr addrspace(2) %argbuf, ptr addrspace(1) %out) {
entry:
  %ctx = alloca %struct.LocalCtx, align 8
  %p0 = load ptr addrspace(2), ptr addrspace(2) %argbuf, align 8
  %ctx_field = getelementptr inbounds %struct.LocalCtx, ptr %ctx, i64 0, i32 0
  store ptr addrspace(2) %p0, ptr %ctx_field, align 8
  %c = icmp eq ptr addrspace(1) %out, null
  br i1 %c, label %reload_bb, label %join_bb

reload_bb:
  %p_reload = load ptr addrspace(2), ptr %ctx_field, align 8
  br label %join_bb

join_bb:
  %p_phi = phi ptr addrspace(2) [ %p0, %entry ], [ %p_reload, %reload_bb ]
  %fld1 = getelementptr inbounds %struct.ConstParams, ptr addrspace(2) %p_phi, i64 0, i32 1
  %val = load float, ptr addrspace(2) %fld1, align 4
  store float %val, ptr addrspace(1) %out, align 4
  ret void
}

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(2), ptr addrspace(1))* @test_kernel_bda_phi, !2, !3}
!2 = !{}
!3 = !{!4, !5}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 2, !"air.arg_type_name", !"ArgBuf", !"air.arg_name", !"argbuf"}
!5 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"float", !"air.arg_name", !"out"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("translation must succeed with constant addrspace BDA load into phi");

    assert_vulkan_1_2_valid(&spv);
}

#[test]
fn test_emitted_inliner_dag_above_2000_splices_validates() {
    let mut air = String::from(r#"
target triple = "air64_v27-apple-macosx15.7.0"

define internal fastcc i32 @leaf_add(ptr addrspace(1) %out, i32 %x) #0 {
entry:
  %cmp = icmp eq i32 %x, 0
  br i1 %cmp, label %t, label %e
t:
  %add1 = add i32 %x, 1
  br label %m
e:
  %add2 = add i32 %x, 2
  br label %m
m:
  %res = phi i32 [ %add1, %t ], [ %add2, %e ]
  ret i32 %res
}

define internal fastcc i32 @mid_fanout(ptr addrspace(1) %out, i32 %x) #0 {
entry:
  %cmp = icmp eq i32 %x, 0
  br i1 %cmp, label %b1, label %b2
b2:
  br label %b1
b1:
"#);

    let mut prev_v = String::from("%x");
    for i in 0..46 {
        let next_v = format!("%leaf_res_{i}");
        air.push_str(&format!("  {next_v} = call fastcc i32 @leaf_add(ptr addrspace(1) %out, i32 {prev_v})
"));
        prev_v = next_v;
    }
    air.push_str(&format!("  ret i32 {prev_v}
}}

"));

    air.push_str(r#"
define void @test_kernel_fanout(ptr addrspace(1) %out) {
entry:
"#);

    let mut prev_k = String::from("0");
    for i in 0..45 {
        let next_k = format!("%mid_res_{i}");
        air.push_str(&format!("  {next_k} = call fastcc i32 @mid_fanout(ptr addrspace(1) %out, i32 {prev_k})
"));
        prev_k = next_k;
    }
    air.push_str(&format!("  store i32 {prev_k}, ptr addrspace(1) %out, align 4
  ret void
}}

"));

    air.push_str(r#"
attributes #0 = { noinline }

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1))* @test_kernel_fanout, !2, !3}
!2 = !{}
!3 = !{!4}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"out"}
"#);

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        &air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("DAG > 2000 splices must succeed");

    assert_vulkan_1_2_valid(&spv);
}

#[test]
fn test_emitted_inliner_mutual_recursion_fails_fast() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

define internal fastcc i32 @rec_a(i32 %x) #0 {
entry:
  %cmp = icmp eq i32 %x, 0
  br i1 %cmp, label %t, label %e
t:
  ret i32 0
e:
  %sub = sub i32 %x, 1
  %call = call fastcc i32 @rec_b(i32 %sub)
  ret i32 %call
}

define internal fastcc i32 @rec_b(i32 %x) #0 {
entry:
  %cmp = icmp eq i32 %x, 0
  br i1 %cmp, label %t, label %e
t:
  ret i32 1
e:
  %sub = sub i32 %x, 1
  %call = call fastcc i32 @rec_a(i32 %sub)
  ret i32 %call
}

define void @test_kernel_mutrec(ptr addrspace(1) %out) {
entry:
  %res = call fastcc i32 @rec_a(i32 5)
  store i32 %res, ptr addrspace(1) %out, align 4
  ret void
}

attributes #0 = { noinline }

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1))* @test_kernel_mutrec, !2, !3}
!2 = !{}
!3 = !{!4}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"out"}
"#;

    let res = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    );
    assert!(res.is_err(), "mutual recursion must fail translation");
    let err = res.err().unwrap();
    assert!(
        err.contains("recursive") || err.contains("calls itself"),
        "error message must mention recursion or calling itself, got: {err}"
    );
}

#[test]
fn test_emitted_inliner_composite_insert_copy_param_extract_validates() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.Payload = type { i32, float }

define internal fastcc i32 @helper_extract(%struct.Payload %p) #0 {
entry:
  %fld0 = extractvalue %struct.Payload %p, 0
  %cmp = icmp sgt i32 %fld0, 0
  br i1 %cmp, label %pos, label %neg
pos:
  %add = add i32 %fld0, 10
  br label %exit
neg:
  %sub = sub i32 %fld0, 10
  br label %exit
exit:
  %res = phi i32 [ %add, %pos ], [ %sub, %neg ]
  ret i32 %res
}

define internal fastcc i32 @outer_insert(i32 %val) #0 {
entry:
  %cmp = icmp eq i32 %val, 0
  br i1 %cmp, label %bb1, label %bb2
bb1:
  %ins0 = insertvalue %struct.Payload undef, i32 %val, 0
  %ins1 = insertvalue %struct.Payload %ins0, float 1.0, 1
  %call1 = call fastcc i32 @helper_extract(%struct.Payload %ins1)
  br label %exit
bb2:
  %ins2 = insertvalue %struct.Payload undef, i32 42, 0
  %ins3 = insertvalue %struct.Payload %ins2, float 2.0, 1
  %call2 = call fastcc i32 @helper_extract(%struct.Payload %ins3)
  br label %exit
exit:
  %res = phi i32 [ %call1, %bb1 ], [ %call2, %bb2 ]
  ret i32 %res
}

define void @test_kernel_composite_extract(ptr addrspace(1) %out, ptr addrspace(1) %in) {
entry:
  %v = load i32, ptr addrspace(1) %in, align 4
  %res = call fastcc i32 @outer_insert(i32 %v)
  store i32 %res, ptr addrspace(1) %out, align 4
  ret void
}

attributes #0 = { noinline }

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1), ptr addrspace(1))* @test_kernel_composite_extract, !2, !3}
!2 = !{}
!3 = !{!4, !5}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"out"}
!5 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"in"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("composite insert / copy param extract translation must succeed");

    assert_vulkan_1_2_valid(&spv);
}


#[test]
fn test_dynamic_struct_index_subword_and_many_chains_validates() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.Storage = type { [64 x i32] }

define void @test_kernel_subword_chains(ptr addrspace(1) %buf, ptr addrspace(1) %in) {
entry:
  %priv = alloca [16 x i32], align 16
  %dyn_idx = load i32, ptr addrspace(1) %in, align 4

  ; Dynamic private array access chains
  %priv_idx = and i32 %dyn_idx, 15
  %priv_ext = zext i32 %priv_idx to i64
  %priv_ptr = getelementptr inbounds [16 x i32], ptr %priv, i64 0, i64 %priv_ext
  store i32 42, ptr %priv_ptr, align 4
  %priv_val = load i32, ptr %priv_ptr, align 4

  ; Dynamic subword reinterpret load/store on StorageBuffer { [N x i32] }
  ; i16 subword reinterpret
  %sub_idx16 = and i32 %dyn_idx, 127
  %sub_ext16 = zext i32 %sub_idx16 to i64
  %ptr16 = getelementptr inbounds i16, ptr addrspace(1) %buf, i64 %sub_ext16
  %val16 = load i16, ptr addrspace(1) %ptr16, align 2
  %val16_inc = add i16 %val16, 1
  store i16 %val16_inc, ptr addrspace(1) %ptr16, align 2

  ; i8 subword reinterpret
  %sub_idx8 = and i32 %dyn_idx, 255
  %sub_ext8 = zext i32 %sub_idx8 to i64
  %ptr8 = getelementptr inbounds i8, ptr addrspace(1) %buf, i64 %sub_ext8
  %val8 = load i8, ptr addrspace(1) %ptr8, align 1
  %val8_inc = add i8 %val8, 1
  store i8 %val8_inc, ptr addrspace(1) %ptr8, align 1

  ; Dynamic word access chain into StorageBuffer
  %buf_word_ptr = getelementptr inbounds %struct.Storage, ptr addrspace(1) %buf, i64 0, i32 0, i64 %priv_ext
  store i32 %priv_val, ptr addrspace(1) %buf_word_ptr, align 4

  ret void
}

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1), ptr addrspace(1))* @test_kernel_subword_chains, !2, !3}
!2 = !{}
!3 = !{!4, !5}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"Storage", !"air.arg_name", !"buf"}
!5 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"in"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("dynamic struct index subword and access chains translation must succeed");

    assert_vulkan_1_2_valid(&spv);
}

#[test]
fn test_relooped_constant_bda_gep_phi_helper_inlined_twice_validates() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.Params = type { i32, i32 }
%struct.ArgBuf = type { ptr addrspace(2) }

define internal fastcc i32 @helper_reloop_phi(ptr addrspace(2) %param_ptr, i32 %n) {
entry:
  %slot = alloca ptr addrspace(2), align 8
  store ptr addrspace(2) %param_ptr, ptr %slot, align 8
  br label %init

loop_hdr:
  %p = phi ptr addrspace(2) [ %gep, %init ], [ %p_next, %latch ]
  %i = phi i32 [ 0, %init ], [ %i_next, %latch ]
  %done = icmp sge i32 %i, %n
  br i1 %done, label %exit, label %latch

init:
  %base = load ptr addrspace(2), ptr %slot, align 8
  %gep = getelementptr inbounds %struct.Params, ptr addrspace(2) %base, i64 0, i32 0
  br label %loop_hdr

latch:
  %p_next = getelementptr inbounds i32, ptr addrspace(2) %p, i64 1
  %i_next = add nsw i32 %i, 1
  br label %loop_hdr

exit:
  %res = load i32, ptr addrspace(2) %p, align 4
  ret i32 %res
}

define void @test_kernel_reloop_twice(ptr addrspace(2) %argbuf, ptr addrspace(1) %out) {
entry:
  %p0 = load ptr addrspace(2), ptr addrspace(2) %argbuf, align 8
  %r1 = call fastcc i32 @helper_reloop_phi(ptr addrspace(2) %p0, i32 2)
  %r2 = call fastcc i32 @helper_reloop_phi(ptr addrspace(2) %p0, i32 3)
  %sum = add i32 %r1, %r2
  store i32 %sum, ptr addrspace(1) %out, align 4
  ret void
}

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(2), ptr addrspace(1))* @test_kernel_reloop_twice, !2, !3}
!2 = !{}
!3 = !{!4, !5}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 2, !"air.arg_type_name", !"ArgBuf", !"air.arg_name", !"argbuf"}
!5 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"out"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("relooped constant BDA gep phi helper inlined twice must translate");

    assert_vulkan_1_2_valid(&spv);
}

#[test]
fn test_bindless_device_texture_helper_inlined_in_divergent_branches_validates() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.TexSlot = type { ptr addrspace(1) }
%struct.ArgBuf = type { ptr addrspace(1), ptr addrspace(1), i32 }

define internal fastcc <4 x float> @sample_from_heap(ptr addrspace(1) %entry_ptr) {
entry:
  %t_ptr = getelementptr inbounds %struct.TexSlot, ptr addrspace(1) %entry_ptr, i64 0, i32 0
  %tex = load ptr addrspace(1), ptr addrspace(1) %t_ptr, align 8
  %read = tail call { <4 x float>, i8 } @air.read_texture_2d.v4f32(ptr addrspace(1) %tex, <2 x i32> zeroinitializer, i32 0)
  %color = extractvalue { <4 x float>, i8 } %read, 0
  ret <4 x float> %color
}

define void @test_kernel_bindless_branches(ptr addrspace(2) %argbuf, ptr addrspace(1) %out) {
entry:
  %p0 = load ptr addrspace(1), ptr addrspace(2) %argbuf, align 8
  %gep1 = getelementptr inbounds %struct.ArgBuf, ptr addrspace(2) %argbuf, i64 0, i32 1
  %p1 = load ptr addrspace(1), ptr addrspace(2) %gep1, align 8
  %gep_cond = getelementptr inbounds %struct.ArgBuf, ptr addrspace(2) %argbuf, i64 0, i32 2
  %cond = load i32, ptr addrspace(2) %gep_cond, align 4
  %c = icmp ne i32 %cond, 0
  br i1 %c, label %then, label %else

then:
  %res_then = call fastcc <4 x float> @sample_from_heap(ptr addrspace(1) %p0)
  br label %join

else:
  %res_else = call fastcc <4 x float> @sample_from_heap(ptr addrspace(1) %p1)
  br label %join

join:
  %val = phi <4 x float> [ %res_then, %then ], [ %res_else, %else ]
  store <4 x float> %val, ptr addrspace(1) %out, align 16
  ret void
}

declare { <4 x float>, i8 } @air.read_texture_2d.v4f32(ptr addrspace(1), <2 x i32>, i32)

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(2), ptr addrspace(1))* @test_kernel_bindless_branches, !2, !3}
!2 = !{}
!3 = !{!4, !5}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 2, !"air.arg_type_name", !"ArgBuf", !"air.arg_name", !"argbuf"}
!5 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"float4", !"air.arg_name", !"out"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("bindless device texture helper inlined in divergent branches must translate");

    assert_vulkan_1_2_valid(&spv);
}


fn assert_no_under_aligned_loads(spv_bytes: &[u8]) {
    let m = rspirv::dr::load_bytes(spv_bytes).expect("load spv");
    let mut type_byte_sizes: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    for inst in &m.types_global_values {
        match inst.class.opcode {
            rspirv::spirv::Op::TypeInt | rspirv::spirv::Op::TypeFloat => {
                if let (Some(id), Some(rspirv::dr::Operand::LiteralBit32(bits))) = (inst.result_id, inst.operands.first()) {
                    type_byte_sizes.insert(id, bits / 8);
                }
            }
            rspirv::spirv::Op::TypeVector => {
                if let (Some(id), Some(rspirv::dr::Operand::IdRef(elem_ty)), Some(rspirv::dr::Operand::LiteralBit32(lanes))) = (inst.result_id, inst.operands.first(), inst.operands.get(1)) {
                    if let Some(elem_size) = type_byte_sizes.get(elem_ty) {
                        type_byte_sizes.insert(id, elem_size * lanes);
                    }
                }
            }
            _ => {}
        }
    }

    let mut under_aligned_loads = 0;
    for func in &m.functions {
        for block in &func.blocks {
            for inst in &block.instructions {
                if inst.class.opcode == rspirv::spirv::Op::Load {
                    let size_b = inst.result_type.and_then(|t| type_byte_sizes.get(&t).copied()).unwrap_or(0);
                    for (idx, op) in inst.operands.iter().enumerate() {
                        if let rspirv::dr::Operand::MemoryAccess(flags) = op {
                            if flags.contains(rspirv::spirv::MemoryAccess::ALIGNED) {
                                if let Some(rspirv::dr::Operand::LiteralBit32(align)) = inst.operands.get(idx + 1) {
                                    if size_b > *align {
                                        under_aligned_loads += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(under_aligned_loads, 0, "Found {under_aligned_loads} under-aligned OpLoad instructions (size_B > align)");
}

fn assert_no_under_aligned_stores(spv_bytes: &[u8]) {
    let m = rspirv::dr::load_bytes(spv_bytes).expect("load spv");
    let mut type_byte_sizes: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    for inst in &m.types_global_values {
        match inst.class.opcode {
            rspirv::spirv::Op::TypeInt | rspirv::spirv::Op::TypeFloat => {
                if let (Some(id), Some(rspirv::dr::Operand::LiteralBit32(bits))) = (inst.result_id, inst.operands.first()) {
                    type_byte_sizes.insert(id, bits / 8);
                }
            }
            rspirv::spirv::Op::TypeVector => {
                if let (Some(id), Some(rspirv::dr::Operand::IdRef(elem_ty)), Some(rspirv::dr::Operand::LiteralBit32(lanes))) = (inst.result_id, inst.operands.first(), inst.operands.get(1)) {
                    if let Some(elem_size) = type_byte_sizes.get(elem_ty) {
                        type_byte_sizes.insert(id, elem_size * lanes);
                    }
                }
            }
            _ => {}
        }
    }

    let mut id_types: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    for inst in &m.types_global_values {
        if let (Some(id), Some(ty)) = (inst.result_id, inst.result_type) {
            id_types.insert(id, ty);
        }
    }
    for func in &m.functions {
        for param in &func.parameters {
            if let (Some(id), Some(ty)) = (param.result_id, param.result_type) {
                id_types.insert(id, ty);
            }
        }
        for block in &func.blocks {
            for inst in &block.instructions {
                if let (Some(id), Some(ty)) = (inst.result_id, inst.result_type) {
                    id_types.insert(id, ty);
                }
            }
        }
    }

    let mut under_aligned_stores = 0;
    for func in &m.functions {
        for block in &func.blocks {
            for inst in &block.instructions {
                if inst.class.opcode == rspirv::spirv::Op::Store {
                    let val_id = match inst.operands.get(1) {
                        Some(rspirv::dr::Operand::IdRef(v)) => *v,
                        _ => 0,
                    };
                    let size_b = id_types.get(&val_id).and_then(|t| type_byte_sizes.get(t).copied()).unwrap_or(0);
                    for (idx, op) in inst.operands.iter().enumerate() {
                        if let rspirv::dr::Operand::MemoryAccess(flags) = op {
                            if flags.contains(rspirv::spirv::MemoryAccess::ALIGNED) {
                                if let Some(rspirv::dr::Operand::LiteralBit32(align)) = inst.operands.get(idx + 1) {
                                    if size_b > *align {
                                        under_aligned_stores += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(under_aligned_stores, 0, "Found {under_aligned_stores} under-aligned OpStore instructions (size_B > align)");
}

#[test]
fn bda_vector_loads_split_to_element_aligned_scalars() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.ReadWriteBuf = type { ptr addrspace(1), ptr addrspace(1) }
%struct.ReadOnlyBuf = type { ptr addrspace(2) }

define void @bda_vector_loads_split_to_element_aligned_scalars(ptr addrspace(1) %rw_buf, ptr addrspace(2) %ro_buf, ptr addrspace(1) %out) {
entry:
  %p_rw0 = load ptr addrspace(1), ptr addrspace(1) %rw_buf, align 8
  %gep_rw1 = getelementptr inbounds %struct.ReadWriteBuf, ptr addrspace(1) %rw_buf, i64 0, i32 1
  %p_rw1 = load ptr addrspace(1), ptr addrspace(1) %gep_rw1, align 8
  %p_ro0 = load ptr addrspace(2), ptr addrspace(2) %ro_buf, align 8

  %v4f = load <4 x float>, ptr addrspace(1) %p_rw0, align 4
  %v3f = load <3 x float>, ptr addrspace(2) %p_ro0, align 4
  %v4i8 = load <4 x i8>, ptr addrspace(1) %p_rw1, align 1

  %e0 = extractelement <4 x float> %v4f, i32 0
  %e1 = extractelement <3 x float> %v3f, i32 0
  %e2_raw = extractelement <4 x i8> %v4i8, i32 0
  %e2_i32 = sext i8 %e2_raw to i32
  %e2 = sitofp i32 %e2_i32 to float

  %sum0 = fadd float %e0, %e1
  %sum1 = fadd float %sum0, %e2
  store float %sum1, ptr addrspace(1) %out, align 4
  ret void
}

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1), ptr addrspace(2), ptr addrspace(1))* @bda_vector_loads_split_to_element_aligned_scalars, !2, !3}
!2 = !{}
!3 = !{!4, !5, !6}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"ReadWriteBuf", !"air.arg_name", !"rw_buf"}
!5 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read", !"air.address_space", i32 2, !"air.arg_type_name", !"ReadOnlyBuf", !"air.arg_name", !"ro_buf"}
!6 = !{i32 2, !"air.buffer", !"air.location_index", i32 2, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"float", !"air.arg_name", !"out"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("bda vector loads must translate successfully");

    assert_vulkan_1_2_valid(&spv);
    assert_no_under_aligned_loads(&spv);
}

#[test]
fn bda_vector_stores_split_to_element_aligned_scalars() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.StoreBuf = type { ptr addrspace(1), ptr addrspace(1) }
%struct.InputBuf = type { <4 x half>, <4 x float> }

define void @bda_vector_stores_split_to_element_aligned_scalars(ptr addrspace(1) %buf, ptr addrspace(1) %in) {
entry:
  %p_half = load ptr addrspace(1), ptr addrspace(1) %buf, align 8
  %gep_float = getelementptr inbounds %struct.StoreBuf, ptr addrspace(1) %buf, i64 0, i32 1
  %p_float = load ptr addrspace(1), ptr addrspace(1) %gep_float, align 8

  %h4_ptr = getelementptr inbounds %struct.InputBuf, ptr addrspace(1) %in, i64 0, i32 0
  %h4 = load <4 x half>, ptr addrspace(1) %h4_ptr, align 8
  %f4_ptr = getelementptr inbounds %struct.InputBuf, ptr addrspace(1) %in, i64 0, i32 1
  %f4 = load <4 x float>, ptr addrspace(1) %f4_ptr, align 16

  store <4 x half> %h4, ptr addrspace(1) %p_half, align 2
  store <4 x float> %f4, ptr addrspace(1) %p_float, align 4
  ret void
}

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1), ptr addrspace(1))* @bda_vector_stores_split_to_element_aligned_scalars, !2, !3}
!2 = !{}
!3 = !{!4, !5}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"StoreBuf", !"air.arg_name", !"buf"}
!5 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"InputBuf", !"air.arg_name", !"in"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("bda vector stores must translate successfully");

    assert_vulkan_1_2_valid(&spv);
    assert_no_under_aligned_stores(&spv);
}

#[test]
fn msl_wrapper_struct_with_output_and_resource_ptrs_skips_scratch_family() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.mtl_VertOut = type { <4 x float>, <2 x float> }
%"struct.metal::texture2d" = type { ptr addrspace(1) }
%struct.mtl_Vert = type { i32, ptr, ptr, ptr addrspace(2) }

define void @msl_wrapper_entry(ptr addrspace(1) %tex, ptr addrspace(2) %mtl_pc, ptr addrspace(1) %out) {
entry:
  %retval = alloca %struct.mtl_VertOut, align 16
  %glyph = alloca %"struct.metal::texture2d", align 8
  %vert_inst = alloca %struct.mtl_Vert, align 8

  %tex_field = getelementptr inbounds %"struct.metal::texture2d", ptr %glyph, i64 0, i32 0
  store ptr addrspace(1) %tex, ptr %tex_field, align 8

  %pos_slot = getelementptr inbounds %struct.mtl_Vert, ptr %vert_inst, i64 0, i32 1
  %pos_out = getelementptr inbounds %struct.mtl_VertOut, ptr %retval, i64 0, i32 0
  store ptr %pos_out, ptr %pos_slot, align 8

  %glyph_slot = getelementptr inbounds %struct.mtl_Vert, ptr %vert_inst, i64 0, i32 2
  store ptr %glyph, ptr %glyph_slot, align 8

  %pc_slot = getelementptr inbounds %struct.mtl_Vert, ptr %vert_inst, i64 0, i32 3
  store ptr addrspace(2) %mtl_pc, ptr %pc_slot, align 8

  %f = load float, ptr addrspace(2) %mtl_pc, align 4
  store float %f, ptr addrspace(1) %out, align 4
  ret void
}

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1), ptr addrspace(2), ptr addrspace(1))* @msl_wrapper_entry, !2, !3}
!2 = !{}
!3 = !{!4, !5, !6}
!4 = !{i32 0, !"air.texture", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_name", !"texture2d", !"air.arg_name", !"tex"}
!5 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read", !"air.address_space", i32 2, !"air.arg_type_name", !"float", !"air.arg_name", !"mtl_pc"}
!6 = !{i32 2, !"air.buffer", !"air.location_index", i32 2, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"float", !"air.arg_name", !"out"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        metal2vulkan::passes::Stage::Kernel,
        metal2vulkan::passes::TransformOptions::default(),
    ).expect("msl wrapper shader must translate successfully");

    assert_vulkan_1_2_valid(&spv);
    let disasm = metal2vulkan::disassemble(&spv).expect("disassembly must succeed");
    assert!(!disasm.contains("__scratch_private"), "must not declare @__scratch_private");
}
