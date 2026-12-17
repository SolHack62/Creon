@echo off
rem Demonstration de recon.exe, en ligne de commande seule, sur un jeu d'essai fictif.
rem Lit l'export et le releve, importe le referentiel SVT, rapproche, restitue le classeur et controle le journal.
rem Tout est ecrit dans le dossier sortie, a cote de ce script ; rien d'autre n'est touche.
setlocal EnableExtensions

set "ICI=%~dp0"
set "RECON=%ICI%recon.exe"
set "DONNEES=%ICI%donnees"
set "SORTIE=%ICI%sortie"
set "BASE=%SORTIE%\demo.sqlite"
set "OP=--mode demo --acteur demo.operateur"
set "AU=20/03/2026"

if not exist "%RECON%" (
    echo recon.exe introuvable a cote de ce script.
    exit /b 1
)
if exist "%SORTIE%" (
    echo Le dossier "%SORTIE%" existe deja : le deplacer ou le retirer pour rejouer la demonstration.
    exit /b 1
)
mkdir "%SORTIE%" || exit /b 1

echo [1/8] Lecture de l'export SYGMA
"%RECON%" lire-sygma "%DONNEES%\export_sygma.xlsx" --base "%BASE%" %OP% > "%SORTIE%\01-lecture-export.json"
call :attendu 0 || exit /b 1

echo [2/8] Lecture du releve PDF
"%RECON%" lire-pdf "%DONNEES%\releve_beac.pdf" --base "%BASE%" %OP% > "%SORTIE%\02-lecture-releve.json"
call :attendu 0 || exit /b 1

echo [3/8] Import du referentiel SVT
"%RECON%" svt importer "%DONNEES%\referentiel_svt.csv" --base "%BASE%" %OP% > "%SORTIE%\03-referentiel.json"
call :attendu 0 || exit /b 1

rem Les pieces sont designees par l'empreinte SHA-256 de leur fichier, celle que la lecture a rendue
call :empreinte "%DONNEES%\export_sygma.xlsx" EXPORT || exit /b 1
call :empreinte "%DONNEES%\releve_beac.pdf" RELEVE || exit /b 1

echo [4/8] Rapprochement au %AU%
"%RECON%" rapprocher --base "%BASE%" --export %EXPORT% --releve %RELEVE% --au %AU% %OP% > "%SORTIE%\04-rapprochement.json"
call :attendu 0 2 || exit /b 1

echo [5/8] Restitution : synthese et classeur
"%RECON%" rapport --base "%BASE%" --rapprochement 1 --vers "%SORTIE%\rapport.xlsx" > "%SORTIE%\05-rapport.json"
call :attendu 0 || exit /b 1

echo [6/8] Verification du journal
"%RECON%" journal verifier --base "%BASE%" > "%SORTIE%\06-journal.json"
call :attendu 0 || exit /b 1

echo [7/8] Tete du journal notee hors de la base
"%RECON%" journal tete --base "%BASE%" --vers "%SORTIE%\tetes_du_journal.txt" > "%SORTIE%\07-tete.json"
call :attendu 0 || exit /b 1

echo [8/8] Etat de la base
"%RECON%" base etat --base "%BASE%" > "%SORTIE%\08-etat.json"
call :attendu 0 || exit /b 1

echo.
echo Demonstration terminee. Resultats dans "%SORTIE%" :
echo   rapport.xlsx (classeur en cinq feuilles), demo.sqlite (base et journal), 0*.json (documents de chaque etape).
exit /b 0

rem Code de sortie de la derniere commande : l'un de ceux donnes, sinon arret avec le code recu.
:attendu
set "CODE=%ERRORLEVEL%"
for %%C in (%*) do if "%CODE%"=="%%C" exit /b 0
echo Echec : code de sortie %CODE%, attendu %*. Voir le message ci-dessus et "%SORTIE%".
exit /b 1

rem Empreinte SHA-256 du fichier %1, en minuscules, rangee dans la variable %2 (certutil, livre avec Windows).
:empreinte
set "%2="
for /f "skip=1 delims=" %%H in ('certutil -hashfile "%~1" SHA256') do if not defined %2 set "%2=%%H"
if not defined %2 (
    echo Empreinte de "%~1" impossible a calculer.
    exit /b 1
)
call set "%2=%%%2: =%%"
exit /b 0
