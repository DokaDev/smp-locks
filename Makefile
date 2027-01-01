# SPDX-License-Identifier: GPL-2.0-or-later
.PHONY: check check-library check-kernel test boot mistakes kernel-mistakes instructions clean

# Each ends in a report of the kernel that is made for it.
REPORTS = page-fault overflow reports too-long slow-report
RUNS = wake instructions measure measure-shared $(REPORTS)

# Everything except the boot. The two parts do not depend on each other: make -j2 check.
check: check-library check-kernel

check-library:
	./dev sh -c 'cargo fmt --check && \
	    cargo clippy --all-targets -- -D warnings && \
	    cargo build --lib --target x86_64-unknown-none && \
	    cargo test'

check-kernel:
	./dev sh -c 'cd kernel && cargo fmt --check && \
	    for run in "" $(RUNS); do \
	        cargo clippy --target-dir /work/build/kernel/target --features "$$run" -- -D warnings && \
	        cargo build --release --target-dir /work/build/kernel/target --features "$$run" || exit 1; \
	    done'
	tools/instructions.py

test:
	./dev cargo test

# In QEMU with the loader of uefi-elf-loader. Needs /dev/kvm; tools/boot.sh tcg does not.
boot:
	for cpus in 1 2 3 4 8; do tools/boot.sh kvm $$cpus || exit 1; done
	for run in $(REPORTS); do tools/boot.sh kvm 8 $$run || exit 1; done
	tools/boot.sh tcg 9 wake

# Single mistakes put into copies of the library, and who notices. In parts: make -j3 mistakes.
MISTAKES = $(addprefix mistakes-,1 2 3)
.PHONY: $(MISTAKES)
mistakes: $(MISTAKES)
$(MISTAKES): mistakes-%:
	DEV_CPUS=2 ./dev tests/mistakes.py $*/3

# The same with the kernel, without KVM. One boot at a time, about 50 minutes.
kernel-mistakes:
	tests/kernel_mistakes.py

# What the compiler makes of each operation of the library.
instructions:
	tools/instructions.py

clean:
	rm -rf build
