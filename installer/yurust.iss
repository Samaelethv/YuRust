; Installateur Windows de YuRust (Inno Setup 6).
; Compilation : ISCC.exe /DAppVersion=x.y.z installer\yurust.iss  (depuis la racine du dépôt)

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{6F0C2D9B-4E57-4A8E-9C1B-7A5D3E2F1B04}
AppName=YuRust
AppVersion={#AppVersion}
AppVerName=YuRust {#AppVersion}
AppPublisher=YuRust
DefaultDirName={localappdata}\Programs\YuRust
DefaultGroupName=YuRust
DisableProgramGroupPage=yes
; Installation pour l'utilisateur courant : pas besoin de droits administrateur.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\target\installer
OutputBaseFilename=YuRust-Setup-{#AppVersion}
SetupIconFile=..\assets\icon\yurust.ico
UninstallDisplayIcon={app}\yurust.exe
UninstallDisplayName=YuRust
WizardStyle=modern
Compression=lzma2/ultra64
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Ferme l'app ouverte avant la mise à jour (même nom que src/instance.rs).
AppMutex=YuRust.SingleInstance
CloseApplications=yes

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\target\release\yurust.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\YuRust"; Filename: "{app}\yurust.exe"
Name: "{group}\{cm:UninstallProgram,YuRust}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\YuRust"; Filename: "{app}\yurust.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\yurust.exe"; Description: "{cm:LaunchProgram,YuRust}"; Flags: nowait postinstall skipifsilent

; Les données (connexion, réglages, statistiques) sont dans %LOCALAPPDATA%\YuRust et ne
; sont pas supprimées à la désinstallation : une réinstallation garde la connexion.
