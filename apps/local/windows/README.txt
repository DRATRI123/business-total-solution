BusinessOS for one Windows computer
===================================

START    Unpack this folder, then double-click "Start BusinessOS.bat" (or BusinessOS.exe).
         A black window opens and then your browser. The first start takes a minute or two.
         Register your business once; after that, sign in.

         Windows may show "Windows protected your PC", because the program carries no paid signature.
         Choose "More info", then "Run anyway" - only if the file came from your own GitHub page.

STOP     Close the black window.

DATA     %LOCALAPPDATA%\BusinessOS (paste this into the address bar of a folder window)
         Everything stays on this computer. No internet is needed.

BACKUP   Once a day at the start, automatically, into the folder "backups" there. The last 14 days are kept.
         They do not help if the computer is lost: copy them to a USB drive or another computer.
         "Back up.bat" makes one now. To restore, drag a backup file onto "Restore.bat". Close BusinessOS first.

UPDATE   Close BusinessOS and replace BusinessOS.exe with the new one. Your data stays. It is backed up before
         the new version changes it.

LIMITS   - Only this computer can use it. Phones and other computers need the server installation.
         - The Marketing pages do not work; they need the server installation.
         - Moving to a server later: there is no import for this data yet.
