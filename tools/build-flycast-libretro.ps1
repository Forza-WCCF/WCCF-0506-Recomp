# Build Flycast's libretro core (flycast_libretro.dll) with MSVC (Visual Studio generator), Release.
# Usage: build-flycast-libretro.ps1 -Src <flycast checkout with patches/flycast applied> [-Build <dir>] [-AotGen <dir>]
# -AotGen links the generated AOT blocks (aot_gen_*.cpp) into the core instead of loading wccf_game.dll
# (needed by VNBA_AOT_VERIFY); such a core holds code derived from the game: never distribute it.
# MSVC has no GL/glext.h (MinGW does): the Khronos header goes into <Build>\include-extra on first use.
param(
	[Parameter(Mandatory = $true)][string]$Src,
	[string]$Build = (Join-Path $Src 'build-msvc-libretro'),
	[string]$AotGen = ''
)
$ErrorActionPreference = 'Continue'
$t0 = Get-Date
$extra = Join-Path $Build 'include-extra'
if (-not (Test-Path "$extra\GL\glext.h")) {
	New-Item -ItemType Directory -Force "$extra\GL", "$extra\KHR" | Out-Null
	Invoke-WebRequest -UseBasicParsing -OutFile "$extra\GL\glext.h" 'https://raw.githubusercontent.com/KhronosGroup/OpenGL-Registry/main/api/GL/glext.h'
	Copy-Item "$Src\core\deps\glad\include\KHR\khrplatform.h" "$extra\KHR\"
}
$inc = $extra -replace '\\', '/'
cmake -S $Src -B $Build -G "Visual Studio 17 2022" -A x64 -DLIBRETRO=ON -DUSE_DX11=OFF -DUSE_VULKAN=OFF `
	"-DCMAKE_C_STANDARD_INCLUDE_DIRECTORIES=$inc" "-DCMAKE_CXX_STANDARD_INCLUDE_DIRECTORIES=$inc" "-DFLYCAST_AOT_DIR=$AotGen" 2>&1
$rc = $LASTEXITCODE
"configure exit $rc after $((Get-Date)-$t0)"
if ($rc -ne 0) { exit $rc }
$t1 = Get-Date
cmake --build $Build --config Release -- /m /v:minimal 2>&1
$rc = $LASTEXITCODE
"build exit $rc after $((Get-Date)-$t1); total $((Get-Date)-$t0)"
exit $rc
