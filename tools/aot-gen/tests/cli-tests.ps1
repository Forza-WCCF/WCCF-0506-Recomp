# SPDX-License-Identifier: GPL-2.0-only
# CLI tests for aot-gen. Run by CTest (or by hand) after the exe is built; exit 0 when all pass.
# The image fixtures are generated here: the repository holds no game data.
param(
	[Parameter(Mandatory = $true)][string]$Exe,
	[switch]$SkipEmptyOut
)
$ErrorActionPreference = 'Stop'
$script:failed = 0

function Pass($name) { Write-Host "PASS $name" }
function Fail($name, $why) { Write-Host "FAIL $name`: $why"; $script:failed++ }
function Check($name, [bool]$ok, $why) { if ($ok) { Pass $name } else { Fail $name $why } }

# FNV-1a over the two bytes of an instruction, as the block table hashes its code.
function Fnv1a([byte[]]$b) {
	[uint64]$h = 2166136261
	foreach ($x in $b) { $h = (($h -bxor $x) * 16777619) % 4294967296 }
	return ('{0:x8}' -f [uint32]$h)
}

function Blocks($dump, $pattern) { ([regex]::Matches($dump, '//@BLOCK ' + $pattern)).Count }

# Quotes a path for the Windows command line the CRT parses (ProcessStartInfo.Arguments).
function Q([string]$s) { '"' + $s + '"' }

# Runs the exe with an explicit argument string (an empty quoted argument stays empty).
function Invoke-Cli([string]$arguments) {
	$psi = New-Object System.Diagnostics.ProcessStartInfo
	$psi.FileName = $Exe
	$psi.Arguments = $arguments
	$psi.UseShellExecute = $false
	$psi.CreateNoWindow = $true
	$psi.RedirectStandardOutput = $true
	$psi.RedirectStandardError = $true
	$p = [System.Diagnostics.Process]::Start($psi)
	$out = $p.StandardOutput.ReadToEnd()
	$err = $p.StandardError.ReadToEnd()
	$p.WaitForExit()
	[pscustomobject]@{ Code = $p.ExitCode; Text = $out + $err }
}

$root = Join-Path $env:TEMP ("aot-gen-cli-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory $root | Out-Null

try {
	# The exe must not need the VC++ redistributable: no import of MSVCP140/VCRUNTIME140.
	$ascii = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Exe))
	Check 'static-runtime' (-not ($ascii -match 'MSVCP140|VCRUNTIME140')) 'the exe still names the VC++ redistributable DLLs'

	# An empty image is an error, not a zero-block run.
	$empty = Join-Path $root 'empty.bin'
	[IO.File]::WriteAllBytes($empty, [byte[]]@())
	$outDir = Join-Path $root 'out-empty'
	$r = Invoke-Cli "--image $(Q $empty) --base 0c020000 --out $(Q $outDir)"
	Check 'empty-image' (($r.Code -ne 0) -and ($r.Text -match 'image is empty')) "exit $($r.Code), output: $($r.Text.Trim())"

	# An odd length is not a whole SH-4 instruction.
	$odd = Join-Path $root 'odd.bin'
	[IO.File]::WriteAllBytes($odd, [byte[]]@(0x0B))
	$outDir = Join-Path $root 'out-odd'
	$r = Invoke-Cli "--image $(Q $odd) --base 0c020000 --out $(Q $outDir)"
	Check 'odd-length-image' (($r.Code -ne 0) -and ($r.Text -match 'whole number')) "exit $($r.Code), output: $($r.Text.Trim())"

	# A minimal valid image: one rts + delay slot at base + 0x1000.
	$tiny = Join-Path $root 'tiny.bin'
	$bytes = New-Object byte[] 0x1004
	$bytes[0x1000] = 0x0B
	$bytes[0x1002] = 0x09
	[IO.File]::WriteAllBytes($tiny, $bytes)

	# Strict hex: a trailing '_' or 'O' on the old strtoul parse decoded a different address.
	$outDir = Join-Path $root 'out-hex'
	$r = Invoke-Cli "--image $(Q $tiny) --base 0x0C02_0000 --out $(Q $outDir)"
	Check 'hex-base-strict' (($r.Code -eq 2) -and ($r.Text -match '--base')) "exit $($r.Code), output: $($r.Text.Trim())"

	$r = Invoke-Cli "--image $(Q $tiny) --entry 0c02000O --out $(Q $outDir)"
	Check 'hex-entry-strict' (($r.Code -eq 2) -and ($r.Text -match '--entry')) "exit $($r.Code), output: $($r.Text.Trim())"

	# The base must be area-3 RAM; an entry outside the image must not be dropped silently.
	$r = Invoke-Cli "--image $(Q $tiny) --base 0c02 --out $(Q $outDir)"
	Check 'base-in-ram' (($r.Code -eq 2) -and ($r.Text -match 'NAOMI RAM')) "exit $($r.Code), output: $($r.Text.Trim())"

	$r = Invoke-Cli "--image $(Q $tiny) --base 0c020000 --entry 0c021800 --out $(Q $outDir)"
	Check 'entry-in-image' (($r.Code -eq 2) -and ($r.Text -match '--entry')) "exit $($r.Code), output: $($r.Text.Trim())"

	# An empty --out must be rejected: the old path built "/seeds.txt" and "/gen" (drive root).
	# -SkipEmptyOut exists for running this file against a build that predates the check.
	if (-not $SkipEmptyOut) {
		$r = Invoke-Cli "--image $(Q $tiny) --out `"`""
		Check 'empty-out' (($r.Code -eq 2) -and ($r.Text -match '--out')) "exit $($r.Code), output: $($r.Text.Trim())"
	}

	# A successful run publishes <out> from <out>.tmp: the files are there and the temp dir is gone.
	$outDir = Join-Path $root 'out-run'
	$r = Invoke-Cli "--image $(Q $tiny) --base 0c020000 --out $(Q $outDir)"
	$genFiles = @(Get-ChildItem (Join-Path $outDir 'gen') -File -ErrorAction SilentlyContinue).Count
	Check 'outputs-on-success' (($r.Code -eq 0) -and (Test-Path (Join-Path $outDir 'seeds.txt')) -and
		(Test-Path (Join-Path $outDir 'dump.cpp')) -and ($genFiles -eq 33) -and -not (Test-Path ($outDir + '.tmp'))) `
		"exit $($r.Code), gen files $genFiles"

	# A trailing separator on --out publishes the same way (no <out>/.tmp inside the target).
	$outTrail = Join-Path $root 'out-trail'
	$r = Invoke-Cli "--image $(Q $tiny) --base 0c020000 --out $(Q ($outTrail + '/'))"
	Check 'out-trailing-separator' (($r.Code -eq 0) -and (Test-Path (Join-Path $outTrail 'seeds.txt')) -and
		-not (Test-Path (Join-Path $outTrail '.tmp')) -and -not (Test-Path ($outTrail + '.tmp'))) "exit $($r.Code), output: $($r.Text.Trim())"

	# A drive root cannot be published by rename: refused before anything is created or removed (DeepSeek C18).
	# A drive letter that does not exist, so the old code (which made "<drive>:.tmp") changes nothing either.
	$noDrive = ('QRSTUVWXYZ'.ToCharArray() | Where-Object { -not (Test-Path "$($_):\") } | Select-Object -First 1)
	# every letter in use: fail, or the run would test ":\" (also refused, without a drive root)
	if ($null -eq $noDrive) { Check 'out-drive-root' $false 'no free drive letter Q-Z to test with' } else {
	$r = Invoke-Cli "--image $(Q $tiny) --base 0c020000 --out $(Q "$($noDrive):\\")"	# quoted "X:\\": the C runtime reads X:\
	Check 'out-drive-root' (($r.Code -ne 0) -and ($r.Text -match 'root')) "exit $($r.Code), output: $($r.Text.Trim())" }

	# A failing run (a switch/expected target is not a block start) must not touch the old outputs.
	$tiny2 = Join-Path $root 'tiny2.bin'
	$bytes2 = New-Object byte[] 0x1008
	$bytes2[0x1004] = 0x0B
	$bytes2[0x1006] = 0x09
	[IO.File]::WriteAllBytes($tiny2, $bytes2)
	$badExpect = Join-Path $root 'bad-expect.txt'
	[IO.File]::WriteAllText($badExpect, "0c020001`n")
	$before = (Get-FileHash (Join-Path $outDir 'dump.cpp') -Algorithm SHA256).Hash
	$r = Invoke-Cli "--image $(Q $tiny2) --base 0c020000 --out $(Q $outDir) --expect $(Q $badExpect)"
	$after = (Get-FileHash (Join-Path $outDir 'dump.cpp') -Algorithm SHA256).Hash
	Check 'failed-run-keeps-outputs' (($r.Code -ne 0) -and ($before -eq $after) -and -not (Test-Path ($outDir + '.tmp'))) `
		"exit $($r.Code), dump changed $($before -ne $after)"

	# --seeds: runtime miss lines ("pc fpu hash size ..."). The pc is seeded for the PR/SZ bits of
	# the fpu column; RM is ignored (e63e376c), so RM=0 and RM=1 lines for one pc make one block.
	# A line whose bytes differ from the image is dropped.
	$nopHash = Fnv1a $bytes[0x1002..0x1003]
	$miss = Join-Path $root 'miss.txt'
	[IO.File]::WriteAllLines($miss, @(
		"0c021002 000000 $nopHash 2 frame-run 0",
		"0c021002 000001 $nopHash 2 frame-run 0"))
	$seedsOut = Join-Path $root 'out-seeds'
	$r = Invoke-Cli "--image $(Q $tiny) --base 0c020000 --out $(Q $seedsOut) --seeds $(Q $miss)"
	$dumpSeeds = if (Test-Path (Join-Path $seedsOut 'dump.cpp')) { Get-Content (Join-Path $seedsOut 'dump.cpp') -Raw } else { '' }
	Check 'seeds-adds-block' (($r.Code -eq 0) -and ((Blocks $dumpSeeds '0C021002 000001') -eq 1)) `
		"exit $($r.Code), RM=1 blocks at 0c021002: $(Blocks $dumpSeeds '0C021002 000001'); $($r.Text.Trim())"

	[IO.File]::WriteAllLines($miss, @("0c021002 100001 $nopHash 2 frame-run 0"))
	$seedsSzOut = Join-Path $root 'out-seeds-sz'
	$r = Invoke-Cli "--image $(Q $tiny) --base 0c020000 --out $(Q $seedsSzOut) --seeds $(Q $miss)"
	$dumpSz = if (Test-Path (Join-Path $seedsSzOut 'dump.cpp')) { Get-Content (Join-Path $seedsSzOut 'dump.cpp') -Raw } else { '' }
	Check 'seeds-pr-sz-key' (($r.Code -eq 0) -and ((Blocks $dumpSz '0C021002 100001') -eq 1) -and ((Blocks $dumpSz '0C021002 000001') -eq 0)) `
		"exit $($r.Code), SZ=1 blocks: $(Blocks $dumpSz '0C021002 100001'), SZ=0 blocks: $(Blocks $dumpSz '0C021002 000001')"

	# PR is the other half of the key (pr-sz seeds): a PR=1 line seeds a PR=1 block, not the
	# default PR=0 one.
	[IO.File]::WriteAllLines($miss, @("0c021002 080001 $nopHash 2 frame-run 0"))
	$seedsPrOut = Join-Path $root 'out-seeds-pr'
	$r = Invoke-Cli "--image $(Q $tiny) --base 0c020000 --out $(Q $seedsPrOut) --seeds $(Q $miss)"
	$dumpPr = if (Test-Path (Join-Path $seedsPrOut 'dump.cpp')) { Get-Content (Join-Path $seedsPrOut 'dump.cpp') -Raw } else { '' }
	Check 'seeds-pr-key' (($r.Code -eq 0) -and ((Blocks $dumpPr '0C021002 080001') -eq 1) -and ((Blocks $dumpPr '0C021002 000001') -eq 0)) `
		"exit $($r.Code), PR=1 blocks: $(Blocks $dumpPr '0C021002 080001'), PR=0 blocks: $(Blocks $dumpPr '0C021002 000001')"

	[IO.File]::WriteAllLines($miss, @("0c021002 000000 00000000 2 frame-run 0"))
	$seedsBadOut = Join-Path $root 'out-seeds-hash'
	$r = Invoke-Cli "--image $(Q $tiny) --base 0c020000 --out $(Q $seedsBadOut) --seeds $(Q $miss)"
	$dumpBad = if (Test-Path (Join-Path $seedsBadOut 'dump.cpp')) { Get-Content (Join-Path $seedsBadOut 'dump.cpp') -Raw } else { '' }
	Check 'seeds-image-bytes' (($r.Code -eq 0) -and ((Blocks $dumpBad '0C021002') -eq 0)) `
		"exit $($r.Code), blocks at 0c021002: $(Blocks $dumpBad '0C021002')"

	# Bounds: an odd pc, a block running past the image end (its hash matches the zero RAM after the
	# image) and a pc before the program are skipped; malformed lines are not counted.
	[IO.File]::WriteAllLines($miss, @(
		"0c021001 000000 $nopHash 2 frame-run 0",
		"0c021002 000000 $(Fnv1a ([byte[]]@(0x09, 0, 0, 0))) 4 frame-run 0",
		"0c010000 000000 $(Fnv1a ([byte[]]@(0, 0))) 2 frame-run 0",
		"garbage", "0c021002 000000", ""))
	$seedsBoundsOut = Join-Path $root 'out-seeds-bounds'
	$r = Invoke-Cli "--image $(Q $tiny) --base 0c020000 --out $(Q $seedsBoundsOut) --seeds $(Q $miss)"
	Check 'seeds-bounds' (($r.Code -eq 0) -and ($r.Text -match 'miss seeds: 3 lines, 3 skipped [^,]*, 0 kept')) `
		"exit $($r.Code), output: $($r.Text.Trim())"

	$r = Invoke-Cli "--image $(Q $tiny) --base 0c020000 --out $(Q $seedsOut) --seeds $(Q (Join-Path $root 'no-such-miss.txt'))"
	Check 'seeds-missing-file' (($r.Code -ne 0) -and ($r.Text -match '--seeds|cannot read')) "exit $($r.Code), output: $($r.Text.Trim())"

	# A float op on constants must not be folded: the block runs under the guest's FPSCR.RM/DN, which
	# its key does not fix. fldi1 fr0; fldi1 fr1; fadd fr0,fr1; rts; nop: folded, 1.0 + 1.0 = 2.0 shows
	# up as the literal 0x40000000; unfolded, only the 1.0 loads (0x3F800000) are constants.
	$fl = New-Object byte[] 0x100a
	([byte[]](0x9D, 0xF0, 0x9D, 0xF1, 0x00, 0xF1, 0x0B, 0x00, 0x09, 0x00)).CopyTo($fl, 0x1000)
	$flImg = Join-Path $root 'float.bin'
	[IO.File]::WriteAllBytes($flImg, $fl)
	$flOut = Join-Path $root 'out-float'
	$r = Invoke-Cli "--image $(Q $flImg) --base 0c020000 --out $(Q $flOut)"
	$dumpFl = if (Test-Path (Join-Path $flOut 'dump.cpp')) { Get-Content (Join-Path $flOut 'dump.cpp') -Raw } else { '' }
	Check 'float-const-not-folded' (($r.Code -eq 0) -and ($dumpFl -match '0x3F800000u') -and -not ($dumpFl -match '0x40000000u')) `
		"exit $($r.Code), 1.0 load: $($dumpFl -match '0x3F800000u'), folded 2.0: $($dumpFl -match '0x40000000u')"
}
finally {
	Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue
}

exit $script:failed
