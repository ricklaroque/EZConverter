; cargo build --release; powershell -File installer\licenses.ps1; ISCC installer\setup.iss
#define Version GetStringFileInfo("..\target\release\EZConverter.exe", "ProductVersion")

[Setup]
AppId={{6B0C7C1E-6B7B-4E0E-9C55-2F1D3A5E7E10}
AppName=EZConverter
AppVersion={#Version}
AppVerName=EZConverter {#Version}
DefaultDirName={localappdata}\Programs\EZConverter
PrivilegesRequired=lowest
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
WizardStyle=modern
SetupIconFile=..\assets\ezconverter.ico
UninstallDisplayIcon={app}\EZConverter.exe
UninstallDisplayName=EZConverter
Compression=lzma2/max
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
OutputBaseFilename=EZConverter-Setup

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "pt"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"

[Messages]
en.FinishedLabelNoIcons=Done! Right-click an image or video and choose "Convert to" or "Shrink to".%n%nOn Windows 11, these options are under "Show more options" (or Shift + right-click).
en.FinishedLabel=Done! Right-click an image or video and choose "Convert to" or "Shrink to".%n%nOn Windows 11, these options are under "Show more options" (or Shift + right-click).
pt.FinishedLabelNoIcons=Pronto! Clique com o botão direito em uma imagem ou vídeo e escolha "Converter para" ou "Fazer caber em".%n%nNo Windows 11, essas opções ficam em "Mostrar mais opções" (ou Shift + botão direito).
pt.FinishedLabel=Pronto! Clique com o botão direito em uma imagem ou vídeo e escolha "Converter para" ou "Fazer caber em".%n%nNo Windows 11, essas opções ficam em "Mostrar mais opções" (ou Shift + botão direito).
es.FinishedLabelNoIcons=¡Listo! Haz clic derecho en una imagen o video y elige "Convertir a" o "Reducir a".%n%nEn Windows 11, estas opciones están en "Mostrar más opciones" (o Shift + clic derecho).
es.FinishedLabel=¡Listo! Haz clic derecho en una imagen o video y elige "Convertir a" o "Reducir a".%n%nEn Windows 11, estas opciones están en "Mostrar más opciones" (o Shift + clic derecho).

[Files]
Source: "..\target\release\EZConverter.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"
Source: "..\NOTICE"; DestDir: "{app}"; DestName: "NOTICE.txt"
Source: "..\dist\THIRD-PARTY.txt"; DestDir: "{app}"

[Run]
Filename: "{app}\EZConverter.exe"; Parameters: "menu --lang {language}"; Flags: waituntilterminated

[UninstallRun]
Filename: "{app}\EZConverter.exe"; Parameters: "menu --remove"; Flags: waituntilterminated; RunOnceId: "menu"
