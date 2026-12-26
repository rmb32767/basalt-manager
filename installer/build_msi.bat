@echo off
setlocal
set "HERE=%~dp0"
set "ROOT=%HERE%.."
set "OUT=%ROOT%\dist"
set "OBJ=%HERE%obj"

if not exist "%ROOT%\target\release\basalt-launcher.exe" (
  echo [msi] target\release\basalt-launcher.exe not found. Run build.bat first.
  exit /b 1
)
if not exist "%ROOT%\mb.dll" (
  echo [msi] mb.dll not found.
  exit /b 1
)

python "%HERE%make_license_rtf.py" "%HERE%license.txt" "%HERE%license.rtf" || exit /b 1

if not exist "%OUT%" mkdir "%OUT%"
if not exist "%OBJ%" mkdir "%OBJ%"

rem WiX v4: prefer the local toolset under ..\..\tools\wix4 (run with dotnet),
rem otherwise fall back to the "wix" command from a globally installed WiX v4 tool.
if not defined WIX4 if exist "%ROOT%\..\tools\wix4\wix\tools\net6.0\any\wix.dll" set "WIX4=%ROOT%\..\tools\wix4"

pushd "%HERE%"
if defined WIX4 (
  dotnet "%WIX4%\wix\tools\net6.0\any\wix.dll" build -arch x64 ^
    -ext "%WIX4%\uiext\wixext4\WixToolset.UI.wixext.dll" ^
    -loc WixUI_zh-CN.wxl -loc ScopeUI_zh-CN.wxl -culture zh-cn ^
    -intermediatefolder obj -pdb obj\BasaltManager.wixpdb ^
    -out "%OUT%\BasaltManager-1.1.0-x64.msi" BasaltManager.wxs
) else (
  wix build -arch x64 -ext WixToolset.UI.wixext ^
    -loc WixUI_zh-CN.wxl -loc ScopeUI_zh-CN.wxl -culture zh-cn ^
    -intermediatefolder obj -pdb obj\BasaltManager.wixpdb ^
    -out "%OUT%\BasaltManager-1.1.0-x64.msi" BasaltManager.wxs
)
set "RC=%ERRORLEVEL%"
popd
if not "%RC%"=="0" exit /b %RC%

echo [msi] Built %OUT%\BasaltManager-1.1.0-x64.msi
endlocal
