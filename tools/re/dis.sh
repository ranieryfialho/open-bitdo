#!/bin/bash
# dis.sh <addr> [span]  - follow a jmp thunk in 8BitDoAdvance.dll and disassemble
# until the first "ret" after "pop ebp". Needs binutils (objdump).
DLL="${DLL:-$(dirname "$0")/../../ref/8BitDo_Ultimate_Software_V2_Windows_V1.38/8BitDoAdvance.dll}"
a=$(( $1 ))
t=$(LC_ALL=C objdump -d -M intel --start-address=$a --stop-address=$((a+5)) "$DLL" | grep -oE 'jmp +0x[0-9a-f]+' | awk '{print $2}')
[ -n "$t" ] && a=$((t))
LC_ALL=C objdump -d -M intel --no-show-raw-insn --start-address=$a --stop-address=$((a+${2:-0x4000})) "$DLL" | awk '{print} /pop +ebp/{p=1} p && /\tret/{exit}'
