@echo off
rem Drop a backup file on this one. The present data is kept beside it.
if "%~1"=="" (
  echo Drag a backup file from %LOCALAPPDATA%\BusinessOS\backups onto this file.
  pause
  exit /b 1
)
"%~dp0BusinessOS.exe" restore "%~1"
