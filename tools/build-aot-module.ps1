# Build wccf_game.dll from generated AOT sources, natively (MSVC, or clang-cl with -ClangCl). Logs timings.
# Usage: build-aot-module.ps1 -Src <flycast checkout, wccf/aot> -Gen <dir with aot_gen_*.cpp> -Build <dir> [-ClangCl]
param(
	[Parameter(Mandatory = $true)][string]$Src,
	[Parameter(Mandatory = $true)][string]$Gen,
	[Parameter(Mandatory = $true)][string]$Build,
	[switch]$ClangCl
)
$ErrorActionPreference = 'Continue'
$t0 = Get-Date
$toolset = @()
if ($ClangCl) {
	# the Visual Studio instance that has the clang-cl toolset (CMake may pick another one)
	$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
	$vs = & $vswhere -latest -requires Microsoft.VisualStudio.Component.VC.Llvm.ClangToolset -property installationPath
	if (-not $vs) { 'no Visual Studio instance with the clang-cl toolset'; exit 2 }
	$toolset = @('-T', 'ClangCL', "-DCMAKE_GENERATOR_INSTANCE=$vs")
}
cmake -S (Join-Path $PSScriptRoot 'aot-module') -B $Build -G "Visual Studio 17 2022" -A x64 @toolset `
	"-DFLYCAST_SRC=$Src" "-DFLYCAST_AOT_GEN=$Gen" 2>&1
$rc = $LASTEXITCODE
"configure exit $rc after $((Get-Date)-$t0)"
if ($rc -ne 0) { exit $rc }
$t1 = Get-Date
cmake --build $Build --config Release -- /m /v:minimal 2>&1
$rc = $LASTEXITCODE
"build exit $rc after $((Get-Date)-$t1); total $((Get-Date)-$t0)"
exit $rc
