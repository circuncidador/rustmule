; Instalador de rustmule para Windows (Inno Setup 6 o 7).
;
; Instala rustmule como servicio de Windows: arranca con el equipo, aunque
; nadie haya iniciado sesión, con la cuenta restringida «Servicio local».
; Cada instalación encima de otra para el servicio, cambia los ficheros y
; lo vuelve a arrancar: así se actualiza. Los datos (C:\ProgramData\rustmule)
; y las descargas no se tocan al actualizar ni al desinstalar.
;
; Compilar (lo hace el CI, .github/workflows/windows.yml):
;   iscc /DAppVersion=0.7.0 /DSourceDir=..\..\rustmule windows\installer\rustmule.iss
; SourceDir es la carpeta del zip: rustmule.exe, rustmule-abrir.exe y web\.
;
; Instalación desatendida: setup.exe /VERYSILENT /DESCARGAS="D:\Descargas"

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\rustmule"
#endif

[Setup]
AppId={{6F3C2B1E-7A44-4C1D-9E5B-52A0C8D1E7F3}
AppName=rustmule
AppVersion={#AppVersion}
AppVerName=rustmule {#AppVersion}
AppPublisher=circuncidador
AppPublisherURL=https://github.com/circuncidador/rustmule
AppSupportURL=https://github.com/circuncidador/rustmule/issues
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\rustmule
DefaultGroupName=rustmule
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=rustmule-{#AppVersion}-windows-instalador
SetupIconFile=rustmule.ico
UninstallDisplayIcon={app}\rustmule.ico
UninstallDisplayName=rustmule
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
; El servicio lo paramos y arrancamos nosotros (PrepareToInstall).
CloseApplications=no
RestartApplications=no

[Languages]
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"

[Tasks]
Name: "ed2k"; Description: "Abrir con rustmule los enlaces ed2k:// de las páginas web"
Name: "escritorio"; Description: "Crear un acceso en el escritorio"; Flags: unchecked

[Files]
Source: "{#SourceDir}\rustmule.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\rustmule-abrir.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\web\*"; DestDir: "{app}\web"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "rustmule.ico"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; La web de la versión anterior (sus ficheros cambian de nombre en cada una).
Type: filesandordirs; Name: "{app}\web"

[INI]
; «rustmule» en el menú Inicio (y en el escritorio): abre su web.
Filename: "{group}\rustmule.url"; Section: "InternetShortcut"; Key: "URL"; String: "http://127.0.0.1:18080/"
Filename: "{group}\rustmule.url"; Section: "InternetShortcut"; Key: "IconFile"; String: "{app}\rustmule.ico"
Filename: "{group}\rustmule.url"; Section: "InternetShortcut"; Key: "IconIndex"; String: "0"
Filename: "{autodesktop}\rustmule.url"; Section: "InternetShortcut"; Key: "URL"; String: "http://127.0.0.1:18080/"; Tasks: escritorio
Filename: "{autodesktop}\rustmule.url"; Section: "InternetShortcut"; Key: "IconFile"; String: "{app}\rustmule.ico"; Tasks: escritorio
Filename: "{autodesktop}\rustmule.url"; Section: "InternetShortcut"; Key: "IconIndex"; String: "0"; Tasks: escritorio

[UninstallDelete]
Type: files; Name: "{group}\rustmule.url"
Type: files; Name: "{autodesktop}\rustmule.url"

[Registry]
; rustmule-abrir:<vale>: la web del servicio lo usa para abrir una descarga
; en tu escritorio (un servicio no puede). Siempre.
Root: HKLM; Subkey: "Software\Classes\rustmule-abrir"; ValueType: string; ValueName: ""; ValueData: "URL:rustmule-abrir"; Flags: uninsdeletekey
Root: HKLM; Subkey: "Software\Classes\rustmule-abrir"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKLM; Subkey: "Software\Classes\rustmule-abrir\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\rustmule.ico"""
Root: HKLM; Subkey: "Software\Classes\rustmule-abrir\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\rustmule-abrir.exe"" ""%1"""
; ed2k:// (si se marca): también por rustmule-abrir.exe, sin ventana negra.
Root: HKLM; Subkey: "Software\Classes\ed2k"; ValueType: string; ValueName: ""; ValueData: "URL:ed2k Protocol"; Flags: uninsdeletekey; Tasks: ed2k
Root: HKLM; Subkey: "Software\Classes\ed2k"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Tasks: ed2k
Root: HKLM; Subkey: "Software\Classes\ed2k\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\rustmule.ico"""; Tasks: ed2k
Root: HKLM; Subkey: "Software\Classes\ed2k\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\rustmule-abrir.exe"" ""%1"""; Tasks: ed2k

[Run]
Filename: "http://127.0.0.1:18080/"; Description: "Abrir rustmule"; Flags: postinstall shellexec nowait skipifsilent

[Code]
var
  DownloadsPage: TInputDirWizardPage;

function DataRoot(): String;
begin
  Result := ExpandConstant('{commonappdata}\rustmule');
end;

function DefaultDownloads(): String;
begin
  Result := ExpandConstant('{%PUBLIC|C:\Users\Public}') + '\Downloads\rustmule';
end;

procedure InitializeWizard();
var
  Folder: String;
begin
  DownloadsPage := CreateInputDirPage(wpSelectDir,
    'Carpeta de descargas',
    '¿Dónde quieres que rustmule guarde lo que descargues?',
    'Lo que termines de descargar aparecerá en esta carpeta. Luego puedes abrirla desde rustmule, '
      + 'en Configuración → Abrir carpeta.' + #13#10#13#10
      + 'Si no sabes cuál elegir, deja la que viene: la pueden abrir todos los usuarios de este equipo.',
    False, '');
  DownloadsPage.Add('');
  // La de la vez anterior; en instalación desatendida, /DESCARGAS="...".
  Folder := ExpandConstant('{param:DESCARGAS|}');
  if Folder = '' then
    Folder := GetPreviousData('Descargas', DefaultDownloads());
  DownloadsPage.Values[0] := Folder;
end;

procedure RegisterPreviousData(PreviousDataKey: Integer);
begin
  SetPreviousData(PreviousDataKey, 'Descargas', DownloadsPage.Values[0]);
end;

// Runs a program without a window and waits; -1 if it could not start.
function RunHidden(const FileName, Params: String): Integer;
begin
  if not Exec(FileName, Params, '', SW_HIDE, ewWaitUntilTerminated, Result) then
    Result := -1;
  Log(Format('%s %s -> %d', [FileName, Params, Result]));
end;

// Antes de copiar nada: si ya hay un rustmule instalado, parar su servicio
// (guarda las descargas a medias) para poder cambiar sus ficheros.
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  RunHidden(ExpandConstant('{sys}\net.exe'), 'stop rustmule');
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Env: TArrayOfString;
  Exe, Netsh: String;
begin
  if CurStep <> ssPostInstall then
    exit;
  // Los ajustes que el servicio lee del instalador. Los tuyos van en
  // rustmule.env, en la misma carpeta, y el instalador no lo toca nunca.
  ForceDirectories(DataRoot());
  ForceDirectories(DownloadsPage.Values[0]);
  SetArrayLength(Env, 3);
  Env[0] := '# Lo escribe el instalador en cada instalación: no lo cambies aquí.';
  Env[1] := '# Tus ajustes van en rustmule.env, en esta misma carpeta.';
  Env[2] := 'RUSTMULE_INCOMING_DIR=' + DownloadsPage.Values[0];
  SaveStringsToUTF8File(DataRoot() + '\instalador.env', Env, False);

  Exe := ExpandConstant('{app}\rustmule.exe');
  // Crea el servicio o lo actualiza, y da permisos en datos y descargas.
  if RunHidden(Exe, 'service install') <> 0 then
    SuppressibleMsgBox('No se pudo instalar el servicio de rustmule. El registro de la instalación '
      + 'tiene los detalles.', mbError, MB_OK, IDOK);

  // Un servicio no puede mostrar el aviso del Firewall: la regla, ya.
  Netsh := ExpandConstant('{sys}\netsh.exe');
  RunHidden(Netsh, 'advfirewall firewall delete rule name="rustmule"');
  RunHidden(Netsh, 'advfirewall firewall add rule name="rustmule" dir=in action=allow enable=yes profile=any program="' + Exe + '"');

  if RunHidden(ExpandConstant('{sys}\net.exe'), 'start rustmule') <> 0 then
    SuppressibleMsgBox('rustmule se ha instalado, pero su servicio no ha arrancado. Mira '
      + DataRoot() + '\rustmule.log', mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep <> usUninstall then
    exit;
  RunHidden(ExpandConstant('{app}\rustmule.exe'), 'service uninstall');
  RunHidden(ExpandConstant('{sys}\netsh.exe'), 'advfirewall firewall delete rule name="rustmule"');
end;
