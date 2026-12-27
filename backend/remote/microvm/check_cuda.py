"""Exercise the actual CUDA driver inside a managed NVIDIA guest, without a toolkit."""
import ctypes as c
import os
import sys
from pathlib import Path

if os.environ.get("ZENTRALE_SANDBOX") != "microvm":
    raise RuntimeError("run inside the guest")
driver = c.CDLL("libcuda.so.1")


def cuda(name, *args):
    status = getattr(driver, "cu" + name)(*args)
    if status:
        raise RuntimeError(f"cu{name} returned {status}")


cuda("Init", 0)
device = c.c_int()
cuda("DeviceGet", c.byref(device), 0)
name = c.create_string_buffer(256)
cuda("DeviceGetName", name, len(name), device)
context, module, kernel, output = (c.c_void_p() for _ in range(4))
cuda("CtxCreate_v2", c.byref(context), 0, device)
ptx = b""".version 6.4
.target sm_75
.address_size 64
.visible .entry squares(.param .u64 dst) {
    .reg .b32 %r<4>;
    .reg .b64 %rd<3>;
    ld.param.u64 %rd0, [dst];
    mov.u32 %r0, %ctaid.x;
    mov.u32 %r1, %tid.x;
    mad.lo.u32 %r2, %r0, 128, %r1;
    mul.wide.u32 %rd1, %r2, 4;
    add.u64 %rd2, %rd0, %rd1;
    mul.lo.u32 %r3, %r2, %r2;
    st.global.u32 [%rd2], %r3;
    ret;
}
"""
try:
    cuda("ModuleLoadData", c.byref(module), ptx)
    cuda("ModuleGetFunction", c.byref(kernel), module, b"squares")
    values = (c.c_uint32 * 4096)()
    cuda("MemAlloc_v2", c.byref(output), c.c_size_t(c.sizeof(values)))
    args = (c.c_void_p * 1)(c.addressof(output))
    cuda("LaunchKernel", kernel, 32, 1, 1, 128, 1, 1, 0, None, args, None)
    cuda("CtxSynchronize")
    cuda("MemcpyDtoH_v2", values, output, c.c_size_t(c.sizeof(values)))
    if any(v != i * i for i, v in enumerate(values)):
        raise RuntimeError("incorrect GPU result")
    print(Path("/proc/sys/kernel/random/boot_id").read_text().strip(),
          name.value.decode(), "verified", len(values), "CUDA results", file=sys.stderr)
finally:
    cuda("CtxDestroy_v2", context)
