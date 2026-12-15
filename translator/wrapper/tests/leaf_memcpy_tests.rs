use metal2vulkan::passes::{Stage, TransformOptions};

#[test]
fn test_leaf_memcpy_private_from_function_byte_split_payload() {
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.Src = type { <3 x float>, i32, float, <3 x float>, float, float, float, <3 x float>, <3 x float> }
%struct.Dst = type { <3 x float>, i32, float, <3 x float>, [48 x i8] }

@dst_global = internal global %struct.Dst zeroinitializer

define void @test_split(ptr addrspace(1) %out) {
entry:
  %src = alloca %struct.Src, align 16
  %dst_p0 = getelementptr inbounds %struct.Dst, ptr @dst_global, i64 0
  call void @llvm.memcpy.p0.p0.i64(ptr %dst_p0, ptr %src, i64 96, i1 false)
  ret void
}

declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1))* @test_split, !2, !3}
!2 = !{}
!3 = !{!4}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"out"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        Stage::Kernel,
        TransformOptions::default(),
    ).expect("translation must succeed");

    let disasm = metal2vulkan::disassemble(&spv).expect("disassembly must succeed");
    assert!(disasm.contains("OpShiftRightLogical"), "must contain OpShiftRightLogical");
    assert!(disasm.contains("OpUConvert"), "must contain OpUConvert");
    assert!(disasm.contains("OpStore"), "must contain OpStore");
}

#[test]
fn test_leaf_memcpy_padding_skip() {
    // SheenBsdf has padding at 60..64, 76..80, 92..96.
    // The byte-split path must skip destination i8 leaves in those padding holes and validate.
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.Src = type { <3 x float>, i32, float, <3 x float>, float, float, float, <3 x float>, <3 x float> }
%struct.Dst = type { <3 x float>, i32, float, <3 x float>, [48 x i8] }

@dst_pad = internal global %struct.Dst zeroinitializer

define void @test_pad(ptr addrspace(1) %out) {
entry:
  %src = alloca %struct.Src, align 16
  %dst_p0 = getelementptr inbounds %struct.Dst, ptr @dst_pad, i64 0
  call void @llvm.memcpy.p0.p0.i64(ptr %dst_p0, ptr %src, i64 96, i1 false)
  ret void
}

declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1))* @test_pad, !2, !3}
!2 = !{}
!3 = !{!4}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"out"}
"#;

    let spv = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        Stage::Kernel,
        TransformOptions::default(),
    ).expect("translation with padding skip must succeed");

    let module_path = std::env::temp_dir().join(format!("test_pad_{}.spv", std::process::id()));
    std::fs::write(&module_path, &spv).expect("write spv");
    let out = std::process::Command::new("spirv-val")
        .arg(&module_path)
        .output();
    let _ = std::fs::remove_file(&module_path);
    if let Ok(out) = out {
        assert!(out.status.success(), "spirv-val failed: {}", String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn test_leaf_memcpy_declines_when_dst_leaf_wider_than_src() {
    // Dst has float (4 bytes) at offset 16 where Src has i8 (1 byte).
    // Dst leaf wider than src must decline leaf memcpy.
    let air = r#"
target triple = "air64_v27-apple-macosx15.7.0"

%struct.SrcNarrow = type { [16 x i8], i8, [15 x i8] }
%struct.DstWide = type { [16 x i8], float, [12 x i8] }

@dst_wide = internal global %struct.DstWide zeroinitializer

define void @test_decline(ptr addrspace(1) %out) {
entry:
  %src = alloca %struct.SrcNarrow, align 16
  %dst_p0 = getelementptr inbounds %struct.DstWide, ptr @dst_wide, i64 0
  call void @llvm.memcpy.p0.p0.i64(ptr %dst_p0, ptr %src, i64 32, i1 false)
  ret void
}

declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)

!llvm.module.flags = !{!0}
!air.kernel = !{!1}

!0 = !{i32 2, !"SDK Version", [2 x i32] [i32 27, i32 0]}
!1 = !{void (ptr addrspace(1))* @test_decline, !2, !3}
!2 = !{}
!3 = !{!4}
!4 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_name", !"int", !"air.arg_name", !"out"}
"#;

    let res = metal2vulkan::translate_native_no_retry_constructed_with_options(
        air,
        Stage::Kernel,
        TransformOptions::default(),
    );

    assert!(res.is_err(), "must decline invalid leaf memcpy");
    let err = res.err().unwrap();
    assert!(
        err.contains("llvm.memcpy") || err.contains("unknown callee"),
        "error must mention declined memcpy: {err}"
    );
}
