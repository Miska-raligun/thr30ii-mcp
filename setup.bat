@echo off
cd /d "%~dp0"
py -3 -m venv .venv || python -m venv .venv || goto :fail
.venv\Scripts\python.exe -m pip install -r requirements.txt || goto :fail
echo Done. Run start.bat to open the app.
pause
exit /b 0
:fail
echo Setup failed. Install Python 3.12 or later from python.org first.
pause
exit /b 1
