; Instalador de Esme (Inno Setup 6.7+). Lo compila GitHub Actions en cada release:
;   ISCC /DAppVersion=1.0.5 /DSourceExe=..\target\release\Esme.exe installer\Esme.iss
; Se instala por usuario (sin permisos de administrador) en %LOCALAPPDATA%\Programs\Esme.
; El arte sale de installer/make_art.py.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceExe
  #define SourceExe "..\target\release\Esme.exe"
#endif
#define AppName "Esme"
#define AppExe "Esme.exe"
#define AppUrl "https://github.com/Maurito2004/Esme"

[Setup]
AppId={{2FF42DAC-9748-47D8-A98C-01776C16B1D8}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Maurito2004
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases
AppCopyright=Copyright (c) 2026 Maurito2004 - MIT
VersionInfoVersion={#AppVersion}
VersionInfoDescription=Instalador de {#AppName}
DefaultDirName={localappdata}\Programs\{#AppName}
DisableWelcomePage=no
DisableProgramGroupPage=yes
DisableDirPage=auto
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.18362
OutputDir=..\dist
OutputBaseFilename={#AppName}-Setup-{#AppVersion}
SetupIconFile=..\res\esme.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
InfoBeforeFile=privacidad.txt
; Look propio: noche profunda con el brillo azul y ámbar de la mascota, sin líneas divisorias.
WizardStyle=modern dark hidebevels
WizardBackColor=#0F1018
WizardBackImageFile=art\back-100.png,art\back-125.png,art\back-150.png,art\back-200.png
WizardImageFile=art\side-100.png,art\side-125.png,art\side-150.png,art\side-200.png
WizardSmallImageFile=art\small-100.png,art\small-125.png,art\small-150.png,art\small-200.png

[Languages]
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"

[Messages]
WelcomeLabel1=Te damos la bienvenida a Esme
WelcomeLabel2=Esme es una barra dinámica para Windows: música con letras, el panel Hoy, estante de archivos, portapapeles, Ask y una mascota que te mira.%n%nSe instala solo para tu usuario, sin permisos de administrador. Tocá Siguiente para continuar.
FinishedHeadingLabel=¡Listo! Esme quedó instalada
FinishedLabel=Esme aparece arriba de tu pantalla. Pasá el mouse por la barra para abrirla; con clic derecho en su ícono de la bandeja vas a Ajustes.
InfoBeforeLabel=Qué hace Esme con tus datos (resumen).

[Tasks]
Name: "autostart"; Description: "Iniciar Esme con Windows"
Name: "desktopicon"; Description: "Crear un acceso directo en el escritorio"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; Comment: "Barra dinámica para Windows"
Name: "{userdesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon
; El mismo acceso directo que crea Ajustes -> Iniciar con Windows.
Name: "{userstartup}\{#AppName}"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"; Comment: "Esme - barra dinámica"; Tasks: autostart

[Run]
Filename: "{app}\{#AppExe}"; Description: "Abrir Esme ahora"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Por si el inicio automático se activó desde Ajustes y no desde el instalador.
Type: files; Name: "{userstartup}\{#AppName}.lnk"
Type: dirifempty; Name: "{app}"

[Code]
procedure CloseApp();
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM {#AppExe}', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Sleep(400);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseApp();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  CloseApp();
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if (CurUninstallStep = usPostUninstall) and not UninstallSilent() then
    if MsgBox('¿Borrar también tus datos de Esme (ajustes, portapapeles, estante, tareas y letras guardadas)?' + #13#10#13#10 +
              'Si guardaste una key de Gemini, quitala a mano en Administrador de credenciales -> Credenciales web -> "Esme".',
              mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(ExpandConstant('{userappdata}\Esme'), True, True, True);
end;
