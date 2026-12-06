; Inno Setup 6 installer script for Harmonios Installer (Windows x64)
; Bundles Harmonios Installer.exe + embedded HarmonyOS runtime HAP/HSP templates + hdc + hap-sign-tool.jar

#ifndef MyAppVersion
  #define MyAppVersion "0.2.0"
#endif
#ifndef MyAppSourceDir
  #define MyAppSourceDir "..\dist\windows\nsh-out"
#endif
#ifndef MyOutputDir
  #define MyOutputDir "..\dist\windows"
#endif
#ifndef MyAppExeName
  #define MyAppExeName "Harmonios Installer.exe"
#endif

[Setup]
AppId={{8D4F6A2B-1E7C-4B2E-9F53-7A82C11E484D}
AppName=Harmonios Installer
AppVersion={#MyAppVersion}
AppPublisher=Harmonios
DefaultDirName={autopf}\Harmonios Installer
DefaultGroupName=Harmonios Installer
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
OutputDir={#MyOutputDir}
OutputBaseFilename=Harmonios-Installer-Setup-{#MyAppVersion}-windows-x64

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#MyAppSourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Harmonios Installer"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\Harmonios Installer"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,Harmonios Installer}"; Flags: nowait postinstall skipifsilent
