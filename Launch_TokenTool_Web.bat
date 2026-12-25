@echo off
title TokenTool - Browser Edition (http://127.0.0.1:8080)
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0build_web.ps1" -Mode serve-dist -Port 8080 -Open
pause
