@echo off
if not exist "%~dp0BusinessOS.exe" (
  echo BusinessOS.exe is not in this folder.
  echo.
  echo This is the source code. The program is a separate download:
  echo   https://github.com/dratri123/business-total-solution/actions/workflows/windows.yml
  echo Sign in to GitHub, open the newest green run and download BusinessOS-Windows at the bottom.
  echo If you did download it: extract the whole ZIP first, then start it from the extracted folder.
  echo.
  pause
  exit /b 1
)
rem Close BusinessOS first.
"%~dp0BusinessOS.exe" backup
