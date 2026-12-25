#!/bin/sh
# Rejects a commit that stages a file over 1 MB or with a game-media / binary extension.
# Run by .githooks/pre-commit; "tools/check-no-originals.sh --self-test" checks the name filter.
bad_name() {
	case "$(printf %s "$1" | tr 'A-Z' 'a-z')" in
	*.chd|*.zip|*.7z|*.bin|*.pic|*.iso|*.cue|*.gdi|*.rom|*.exe|*.dll|*.gzf|*.i64|*.idb|*.img|*.raw) return 0 ;;
	esac
	return 1
}
if [ "$1" = "--self-test" ]; then
	bad_name "x/ROM.BIN" && bad_name "cdv-10027.chd" && ! bad_name "README.md" && ! bad_name "tools/a.cpp" && echo "self-test ok" && exit 0
	echo "self-test FAILED"; exit 1
fi
fail=0
for f in $(git diff --cached --name-only --diff-filter=ACMR); do
	if bad_name "$f"; then
		echo "refused: $f has a game-media or binary extension"; fail=1
	fi
	size=$(git cat-file -s ":$f" 2>/dev/null || echo 0)
	if [ "$size" -gt 1048576 ]; then
		echo "refused: $f is over 1 MB ($size bytes)"; fail=1
	fi
done
[ $fail -eq 0 ] || echo "Original or derived game data never goes into this repository."
exit $fail
