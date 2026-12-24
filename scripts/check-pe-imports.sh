#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Reads the imports of every program and library in a Windows package and fails on any that is
# neither in the package nor a DLL every Windows install has. GitHub's Windows runners are not clean
# machines (they carry the Visual C++ Redistributable and more), so a missing runtime DLL would
# never show up just by running the program there.
#
#   bash scripts/check-pe-imports.sh <folder>      needs objdump (MSYS2 binutils) or llvm-objdump
set -euo pipefail
PKG="$1"
fail=0
say() { echo "check-pe-imports: $*" >&2; fail=1; }
OBJDUMP="$(command -v objdump || command -v llvm-objdump || true)"
if [ -z "$OBJDUMP" ]; then
  for d in /c/msys64/mingw64/bin /c/msys64/usr/bin /mingw64/bin; do [ -x "$d/objdump.exe" ] && OBJDUMP="$d/objdump.exe" && break; done
fi
[ -n "$OBJDUMP" ] || { say "no objdump or llvm-objdump to read the imports with"; exit 1; }

# What the package carries, in lower case as Windows compares names.
CARRIED="$(cd "$PKG" && find . -type f | tr A-Z a-z)"
# A library is the package's own when it is at the top, beside the file that wants it, or one folder up from it (Java's
# jvm.dll is in bin/server, and what it needs is beside java.exe in bin).
carried() { # <file> <dll, in lower case>
  local rel dir up
  rel="$(printf '%s' "./${1#"$PKG"/}" | tr A-Z a-z)"; dir="${rel%/*}"; up="${dir%/*}"
  # And Java's libraries in bin need jvm.dll from bin/server, which java.exe has loaded before them.
  grep -qxF -e "./$2" -e "$dir/$2" -e "$up/$2" -e "$dir/server/$2" <<<"$CARRIED"
}
# What every Windows install has (lower case, without .dll), plus api-ms-win-core-*.
ALLOWED=" kernel32 kernelbase user32 gdi32 advapi32 shell32 ole32 oleaut32 ws2_32 bcrypt bcryptprimitives ntdll d3d11 d3d12 dxgi d3dcompiler_47 winmm uxtheme dwmapi imm32 version setupapi cfgmgr32 msvcrt userenv secur32 crypt32 shlwapi comdlg32 comctl32 opengl32 d2d1 dwrite windowscodecs hid wtsapi32 uiautomationcore combase shcore propsys dcomp msimg32 iphlpapi mswsock mmdevapi winspool.drv powrprof dsound winhttp rpcrt4 pdh psapi "
while IFS= read -r f; do
  base="$(basename "$f")"
  for dll in $("$OBJDUMP" -p "$f" 2>/dev/null | sed -n 's/^[[:space:]]*DLL Name: //p' | tr -d '\r'); do
    low="$(echo "$dll" | tr A-Z a-z)"
    stem="${low%.dll}"
    # A package for Windows on Arm (WMP_UCRT=1) may use the UCRT: Windows 10 and later has it, and Arm has no older.
    if [ "${WMP_UCRT:-}" = 1 ]; then case "$low" in ucrtbase.dll|api-ms-win-crt-*) continue ;; esac; fi
    # Never from outside: the C and C++ runtimes aren't on a clean Windows.
    case "$low" in
      vcruntime*|msvcp*|ucrtbase*|api-ms-win-crt-*|libgcc_s*|libwinpthread*|libstdc++*)
        carried "$f" "$low" || { say "$base needs $dll, which a clean Windows hasn't and the package doesn't carry"; continue; } ;;
    esac
    carried "$f" "$low" && continue
    case "$low" in api-ms-win-core-*) continue ;; esac
    case "$ALLOWED" in *" $stem "*) continue ;; esac
    say "$base imports $dll, which is neither in the package nor on the list of DLLs every Windows has"
  done
done < <(find "$PKG" -type f \( -iname '*.exe' -o -iname '*.dll' \))
[ "$fail" = 0 ] && echo "check-pe-imports: all good"
exit "$fail"
