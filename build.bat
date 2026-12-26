@echo off
setlocal
cd /d "%~dp0"

if not exist "mb.dll" (
  echo [build] mb.dll not found in project root.
  exit /b 1
)

cargo build --release || exit /b 1
if errorlevel 1 exit /b 1

if not exist "target\release" mkdir "target\release"
copy /Y "mb.dll" "target\release\mb.dll" >nul || exit /b 1

echo [build] Built target\release\basalt-launcher.exe
endlocal
