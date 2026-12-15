#!/usr/bin/env python3
"""Exercise 3.1 SPIR-V readonly-slot analysis and host-copy binding tracking."""
import pathlib, subprocess, tempfile

root = pathlib.Path(__file__).resolve().parents[1]
source = (root / 'plugin/nvmtl_vk.c').read_text()

def function(start):
    i = source.index(start)
    brace = source.index('{', i)
    depth = 1
    j = brace + 1
    while depth:
        depth += (source[j] == '{') - (source[j] == '}')
        j += 1
    return source[i:j]

code = '\n'.join([
    function('static uint32_t nvmtl_spirv_compute_readonly('),
    function('void nvmtl_vk_get_host_copy_bindings('),
    function('void nvmtl_vk_note_host_copy_binding('),
])

harness = r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <mach/mach.h>
#include <vulkan/vulkan.h>
#include "nvmtl_vk.h"
#define NVMTL_NBUF 32
typedef struct { nvmtl_host_copy_bindings host_copies; } nvmtl_bindtable;
''' + code + r'''
static void check_copy_access(void) {
    #define INS(op, words) ((words << 16) | op)
    uint32_t spv[] = {
        0x07230203u, 0x00010400u, 0, 8, 0,
        INS(14, 3), 0, 1, // Logical GLSL450
        INS(71, 4), 3, 34, 0, INS(71, 4), 3, 33, 0,
        INS(71, 3), 3, 24, // binding zero is NonWritable
        INS(71, 4), 4, 34, 0, INS(71, 4), 4, 33, 1,
        INS(59, 4), 2, 3, 12, INS(59, 4), 2, 4, 12,
        INS(54, 5), 1, 5, 0, 6,
    };
    #undef INS
    assert(nvmtl_spirv_compute_readonly(spv,sizeof spv)==1);
    spv[26]=0; // a second, writable variable on the same binding
    assert(!nvmtl_spirv_compute_readonly(spv,sizeof spv));
    spv[26]=1;
    spv[6]=5348; // PhysicalStorageBuffer64
    assert(!nvmtl_spirv_compute_readonly(spv,sizeof spv));
    spv[6]=0;
    spv[22]=2; // set 2 is the bindless heap
    assert(!nvmtl_spirv_compute_readonly(spv,sizeof spv));
    assert(!nvmtl_spirv_compute_readonly(spv,sizeof spv-1));

    const void *input=(void *)4096, *output=(void *)8192;
    nvmtl_bindtable table={0};
    nvk_cmdbuf c={.table=&table,.compute_encoders=1};
    nvmtl_vk_note_host_copy_binding(&c,input,0);
    nvmtl_vk_note_host_copy_binding(&c,output,1);
    nvmtl_vk_note_host_copy_binding(&c,input,1); // also bound for writing
    nvmtl_vk_note_host_copy_binding(&c,input,0); // rebind cannot lose a previous use
    nvmtl_host_copy_bindings sealed={0};
    nvmtl_vk_get_host_copy_bindings(&c,1,&sealed);
    assert(sealed.count==2 && sealed.buffers[0]==input && sealed.slots[0]==3 &&
           sealed.buffers[1]==output && sealed.slots[1]==2);
    sealed=(nvmtl_host_copy_bindings){0};
    nvmtl_vk_get_host_copy_bindings(&c,2,&sealed); // mixed encoders
    assert(!sealed.count);
    c.direct_sass=1;
    nvmtl_vk_get_host_copy_bindings(&c,1,&sealed);
    assert(!sealed.count);
    c.direct_sass=0;
    for (unsigned i=2; i<=NVMTL_HOST_COPY_TRACK_LIMIT; i++)
        nvmtl_vk_note_host_copy_binding(&c,(void *)(uintptr_t)(12288+16*i),0);
    nvmtl_vk_get_host_copy_bindings(&c,1,&sealed);
    assert(c.host_copy_untracked && !sealed.count);
    puts("PASS: copyback uses explicit descriptor access and keeps writes across aliases and rebinds");
}
int main(void) {
    check_copy_access();
    return 0;
}
'''
with tempfile.TemporaryDirectory() as d:
    p = pathlib.Path(d)
    (p / 'test.c').write_text(harness)
    subprocess.run(['xcrun', 'clang', '-O2', '-Wall', '-Werror', '-fsanitize=address,undefined',
                    '-fno-sanitize-recover=all', '-I' + str(root / 'plugin'),
                    '-I', '/Users/klob0t/Hackintosh/graphics/investigation/nm31-plugin-pluck/Vulkan-Headers/include', str(p / 'test.c'), '-o', str(p / 'test')], check=True)
    subprocess.run([str(p / 'test')], check=True)
