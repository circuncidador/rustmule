@echo off
rem Opens rustmule to the phone (same wifi), with a password.
chcp 65001 >nul
cd /d "%~dp0"
title rustmule para el movil
echo.
echo   Con esto podrás manejar rustmule desde el móvil, en la misma wifi.
echo   Elige una contraseña: la app del móvil te la pedirá la primera vez.
echo   (No hace falta que sea la de tu correo ni la de nada más.)
echo.
:pedir
set "RUSTMULE_API_TOKEN="
set /p "RUSTMULE_API_TOKEN=  Contraseña: "
if not defined RUSTMULE_API_TOKEN goto pedir
set "RUSTMULE_API_ADDR=0.0.0.0:18080"
cls
rustmule.exe
echo.
pause
