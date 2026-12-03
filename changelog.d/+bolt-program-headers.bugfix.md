The glibc Linux wheels no longer abort at startup with `Inconsistency detected by ld.so` on Linux kernels older than
5.18 and under user-mode QEMU: the x86-64 wheel since 0.14.8, the ARM64 wheel since 0.14.3. The release build's strip
step moved the program headers away from where those loaders look for them.
