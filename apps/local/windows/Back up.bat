@echo off
if not exist "%~dp0BusinessOS.exe" (
  echo BusinessOS.exe is not in this folder.
  echo.
  echo This is the source code. The program is a separate download:
  echo   https://github.com/dratri123/business-total-solution/releases
  echo Download BusinessOS-Windows.zip there.
  echo If you did download it: extract the whole ZIP first, then start it from the extracted folder.
  echo.
  pause
  exit /b 1
)
rem Close BusinessOS first.
"%~dp0BusinessOS.exe" backup
