#!/usr/bin/env bash

set -Eeuo pipefail

APP_ID="io.github.lgse.Strata"
DESKTOP_ID="$APP_ID.desktop"
FILE_MANAGER_SERVICE="$APP_ID.FileManager1.service"
ASSUME_YES=no
DRY_RUN=no
PURGE=no
COLOR_RESET="" COLOR_BOLD="" COLOR_DIM="" COLOR_ACCENT="" COLOR_SUCCESS="" COLOR_WARNING="" COLOR_ERROR=""

installer_locale() {
  local messages=${LC_ALL:-${LC_MESSAGES:-${LANG:-C}}} candidate
  local -a candidates
  if [[ $messages == C || $messages == POSIX ]]; then
    printf en
    return
  fi
  IFS=: read -ra candidates <<<"${LANGUAGE:-}"
  candidates+=("$messages")
  for candidate in "${candidates[@]}"; do
    case ${candidate,,} in
      en* | c | c.* | posix*) printf en; return ;;
      pl*) printf pl; return ;;
      fr*) printf fr; return ;;
      de*) printf de; return ;;
      hu*) printf hu; return ;;
      es*) printf es; return ;;
      ja*) printf ja; return ;;
      pt[-_]br*) printf pt-BR; return ;;
      pt*) printf pt-PT; return ;;
      ko*) printf ko; return ;;
      vi*) printf vi; return ;;
      it*) printf it; return ;;
      tr*) printf tr; return ;;
      ru*) printf ru; return ;;
      sv*) printf sv; return ;;
      cs*) printf cs; return ;;
      nl*) printf nl; return ;;
      uk*) printf uk; return ;;
      zh[-_]hant* | zh[-_]tw* | zh[-_]hk* | zh[-_]mo*) printf zh-TW; return ;;
      zh*) printf zh-CN; return ;;
    esac
  done
  printf en
}

# uninstaller-translations:start
# Generated from data/locales/installer.json by scripts/installer_messages.py.
declare -A UNINSTALLER_MESSAGES=()
case "$(installer_locale)" in
  en) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Cannot identify %{path} as the Strata file manager. Check what owns it and move or rename it before retrying.'
    [usage_intro]='Remove the Strata installation created by install.sh, including its desktop integration.'
    [yes_help]='Do not ask for confirmation'
    [dry_run_help]='Show what would be removed without changing anything'
    [purge_help]='Also delete Strata settings, state, and caches'
    [help_help]='Show this help'
    [plan]='Uninstall plan'
    [will_remove]='Remove %{path}'
    [will_run]='Run %{command}'
    [will_restore_folder]='Restore Nautilus as the default folder handler'
    [will_remove_shortcuts]='Remove Strata file-manager keybinds from %{path}'
    [will_purge]='Delete user data in %{path}'
    [dry_run_done]='Dry run: nothing was changed.'
    [nothing]='Nothing from Strata is installed in %{path}.'
    [package_managed]='%{path} was installed by a package manager. Remove it with your package manager instead.'
    [not_root]='Run uninstall.sh as your user, not with sudo or as root.'
    [needs_terminal]='No terminal is available for confirmation; rerun with --yes.'
    [read_failed]='Could not read the confirmation.'
    [confirm]='Remove the Strata installation in %{path}?'
    [cancelled]='Uninstall cancelled. Nothing was changed.'
    [removed]='Strata was uninstalled.'
    [kept_settings]='Settings and user data were kept; rerun with --purge to delete them.'
    [backups_kept]='Hyprland binding backups were kept.'
    [folder_left]='The default folder handler still points to Strata; set another one with xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='The Strata binary is missing, so desktop integration could not be reverted.'
    [integration_failed]='Could not revert %{task}: %{detail}'
    [shortcuts_ambiguous]='Skipped the keybind block in %{path}: the Strata markers are missing or duplicated.'
    [unknown_option]='Unknown option: %{option}'
    [home_missing]='HOME is not set.'
  ) ;;
  hu) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Nem azonosítható a Strata fájlkezelő ezen az útvonalon: %{path}. Ellenőrizze, melyik programhoz tartozik a fájl, majd helyezze át vagy nevezze át, és próbálja újra.'
    [usage_intro]='Eltávolítja az install.sh által létrehozott Strata-telepítést, beleértve az asztali integrációt is.'
    [yes_help]='Ne kérjen megerősítést'
    [dry_run_help]='Mutatja, mi kerülne eltávolításra, anélkül hogy bármit módosítana'
    [purge_help]='A Strata beállításainak, állapotának és gyorsítótárainak törlése is'
    [help_help]='Súgó megjelenítése'
    [plan]='Eltávolítási terv'
    [will_remove]='%{path} eltávolítása'
    [will_run]='%{command} futtatása'
    [will_restore_folder]='A Nautilus visszaállítása alapértelmezett mappakezelőként'
    [will_remove_shortcuts]='A Strata fájlkezelő gyorsbillentyűinek eltávolítása innen: %{path}'
    [will_purge]='Felhasználói adatok törlése itt: %{path}'
    [dry_run_done]='Próba: semmi sem változott.'
    [nothing]='A Strata nincs telepítve ide: %{path}.'
    [package_managed]='A(z) %{path} fájlt csomagkezelő telepítette. Távolítsa el inkább a csomagkezelőjével.'
    [not_root]='A uninstall.sh-t a saját felhasználójaként futtassa, ne sudo-val vagy rootként.'
    [needs_terminal]='Nem érhető el terminál a megerősítéshez; futtassa újra a --yes kapcsolóval.'
    [read_failed]='A megerősítés nem olvasható.'
    [confirm]='Eltávolítja a Strata telepítését itt: %{path}?'
    [cancelled]='Az eltávolítás megszakítva. Semmi sem változott.'
    [removed]='A Strata eltávolítása megtörtént.'
    [kept_settings]='A beállítások és felhasználói adatok megmaradtak; a --purge kapcsolóval törölheti őket.'
    [backups_kept]='A Hyprland gyorsbillentyűinek biztonsági mentései megmaradtak.'
    [folder_left]='Az alapértelmezett mappakezelő továbbra is a Stratára mutat; állítson be másikat ezzel: xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='A Strata bináris fájlja hiányzik, ezért az asztali integráció nem állítható vissza.'
    [integration_failed]='Nem sikerült visszaállítani a következőt: %{task} — %{detail}'
    [shortcuts_ambiguous]='A gyorsbillentyű-blokk kihagyva itt: %{path}: a Strata jelölők hiányoznak vagy duplikáltak.'
    [unknown_option]='Ismeretlen kapcsoló: %{option}'
    [home_missing]='A HOME nincs beállítva.'
  ) ;;
  fr) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Impossible d’identifier %{path} comme le gestionnaire de fichiers Strata. Vérifiez à quel programme ce fichier appartient, puis déplacez-le ou renommez-le avant de réessayer.'
    [usage_intro]='Supprimez l’installation de Strata créée par install.sh, y compris son intégration au bureau.'
    [yes_help]='Ne pas demander de confirmation'
    [dry_run_help]='Afficher ce qui serait supprimé sans rien modifier'
    [purge_help]='Supprimer aussi les paramètres, l’état et les caches de Strata'
    [help_help]='Afficher cette aide'
    [plan]='Plan de désinstallation'
    [will_remove]='Supprimer %{path}'
    [will_run]='Exécuter %{command}'
    [will_restore_folder]='Rétablir Nautilus comme gestionnaire de dossiers par défaut'
    [will_remove_shortcuts]='Supprimer les raccourcis de gestionnaire de fichiers Strata de %{path}'
    [will_purge]='Supprimer les données utilisateur dans %{path}'
    [dry_run_done]='Simulation : aucune modification effectuée.'
    [nothing]='Aucun élément de Strata n’est installé dans %{path}.'
    [package_managed]='%{path} a été installé par un gestionnaire de paquets. Supprimez-le plutôt avec celui-ci.'
    [not_root]='Exécutez uninstall.sh avec votre compte utilisateur, sans sudo ni root.'
    [needs_terminal]='Aucun terminal disponible pour la confirmation ; relancez avec --yes.'
    [read_failed]='Impossible de lire la confirmation.'
    [confirm]='Supprimer l’installation de Strata dans %{path} ?'
    [cancelled]='Désinstallation annulée. Aucune modification effectuée.'
    [removed]='Strata a été désinstallé.'
    [kept_settings]='Les paramètres et données utilisateur ont été conservés ; relancez avec --purge pour les supprimer.'
    [backups_kept]='Les sauvegardes des raccourcis Hyprland ont été conservées.'
    [folder_left]='Le gestionnaire de dossiers par défaut pointe encore vers Strata ; définissez-en un autre avec xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='Le binaire Strata est absent ; l’intégration au bureau n’a pas pu être annulée.'
    [integration_failed]='Impossible d’annuler %{task} : %{detail}'
    [shortcuts_ambiguous]='Bloc de raccourcis ignoré dans %{path} : les marqueurs Strata sont absents ou dupliqués.'
    [unknown_option]='Option inconnue : %{option}'
    [home_missing]='HOME n’est pas défini.'
  ) ;;
  de) UNINSTALLER_MESSAGES=(
    [binary_conflict]='%{path} konnte nicht als Strata-Dateimanager erkannt werden. Prüfen Sie, zu welchem Programm die Datei gehört, und verschieben oder benennen Sie sie um, bevor Sie es erneut versuchen.'
    [usage_intro]='Entfernt die von install.sh erstellte Strata-Installation einschließlich ihrer Desktop-Integration.'
    [yes_help]='Nicht nach einer Bestätigung fragen'
    [dry_run_help]='Anzeigen, was entfernt würde, ohne etwas zu ändern'
    [purge_help]='Auch Strata-Einstellungen, -Zustand und -Caches löschen'
    [help_help]='Diese Hilfe anzeigen'
    [plan]=Deinstallationsplan
    [will_remove]='%{path} entfernen'
    [will_run]='%{command} ausführen'
    [will_restore_folder]='Nautilus wieder als Standard-Dateimanager festlegen'
    [will_remove_shortcuts]='Strata-Tastenkürzel für den Dateimanager aus %{path} entfernen'
    [will_purge]='Benutzerdaten in %{path} löschen'
    [dry_run_done]='Testlauf: Es wurde nichts geändert.'
    [nothing]='In %{path} ist nichts von Strata installiert.'
    [package_managed]='%{path} wurde von einem Paketmanager installiert. Entfernen Sie es stattdessen mit diesem Paketmanager.'
    [not_root]='Führen Sie uninstall.sh als Ihr Benutzerkonto aus, nicht mit sudo oder als root.'
    [needs_terminal]='Kein Terminal für die Bestätigung verfügbar; starten Sie erneut mit --yes.'
    [read_failed]='Die Bestätigung konnte nicht gelesen werden.'
    [confirm]='Die Strata-Installation in %{path} entfernen?'
    [cancelled]='Deinstallation abgebrochen. Es wurden keine Änderungen vorgenommen.'
    [removed]='Strata wurde deinstalliert.'
    [kept_settings]='Einstellungen und Benutzerdaten wurden behalten; starten Sie mit --purge erneut, um sie zu löschen.'
    [backups_kept]='Sicherungen der Hyprland-Tastenkürzel wurden behalten.'
    [folder_left]='Der Standard-Dateimanager verweist noch auf Strata; legen Sie einen anderen mit xdg-mime default <app>.desktop inode/directory fest.'
    [binary_missing]='Die Strata-Binärdatei fehlt, daher konnte die Desktop-Integration nicht rückgängig gemacht werden.'
    [integration_failed]='%{task} konnte nicht rückgängig gemacht werden: %{detail}'
    [shortcuts_ambiguous]='Tastenkürzelblock in %{path} übersprungen: Die Strata-Markierungen fehlen oder sind doppelt vorhanden.'
    [unknown_option]='Unbekannte Option: %{option}'
    [home_missing]='HOME ist nicht gesetzt.'
  ) ;;
  es) UNINSTALLER_MESSAGES=(
    [binary_conflict]='No se puede identificar %{path} como el gestor de archivos Strata. Comprueba a qué programa pertenece y muévelo o cámbiale el nombre antes de volver a intentarlo.'
    [usage_intro]='Elimina la instalación de Strata creada por install.sh, incluida su integración con el escritorio.'
    [yes_help]='No pedir confirmación'
    [dry_run_help]='Mostrar lo que se eliminaría sin cambiar nada'
    [purge_help]='Eliminar también los ajustes, el estado y las cachés de Strata'
    [help_help]='Mostrar esta ayuda'
    [plan]='Plan de desinstalación'
    [will_remove]='Eliminar %{path}'
    [will_run]='Ejecutar %{command}'
    [will_restore_folder]='Restaurar Nautilus como gestor de carpetas predeterminado'
    [will_remove_shortcuts]='Eliminar los atajos del gestor de archivos Strata de %{path}'
    [will_purge]='Eliminar los datos de usuario en %{path}'
    [dry_run_done]='Simulación: no se cambió nada.'
    [nothing]='No hay nada de Strata instalado en %{path}.'
    [package_managed]='Un gestor de paquetes instaló %{path}. Elimínalo mejor con ese gestor.'
    [not_root]='Ejecuta uninstall.sh con tu usuario, no con sudo ni como root.'
    [needs_terminal]='No hay terminal para confirmar; vuelve a ejecutar con --yes.'
    [read_failed]='No se pudo leer la confirmación.'
    [confirm]='¿Eliminar la instalación de Strata en %{path}?'
    [cancelled]='Desinstalación cancelada. No se cambió nada.'
    [removed]='Strata se ha desinstalado.'
    [kept_settings]='Se conservaron los ajustes y los datos de usuario; vuelve a ejecutar con --purge para eliminarlos.'
    [backups_kept]='Se conservaron las copias de seguridad de los atajos de Hyprland.'
    [folder_left]='El gestor de carpetas predeterminado sigue apuntando a Strata; define otro con xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='Falta el binario de Strata, así que no se pudo revertir la integración con el escritorio.'
    [integration_failed]='No se pudo revertir %{task}: %{detail}'
    [shortcuts_ambiguous]='Se omitió el bloque de atajos en %{path}: faltan los marcadores de Strata o están duplicados.'
    [unknown_option]='Opción desconocida: %{option}'
    [home_missing]='HOME no está definido.'
  ) ;;
  ja) UNINSTALLER_MESSAGES=(
    [binary_conflict]='%{path} が Strata ファイルマネージャーであることを確認できません。どのプログラムのファイルかを確認し、移動または名前を変更してから再試行してください。'
    [usage_intro]='install.sh が作成した Strata のインストールとデスクトップ統合を削除します。'
    [yes_help]='確認を求めない'
    [dry_run_help]='変更せずに、削除される内容を表示する'
    [purge_help]='Strata の設定、状態、キャッシュも削除する'
    [help_help]='このヘルプを表示'
    [plan]='アンインストール計画'
    [will_remove]='%{path} を削除'
    [will_run]='%{command} を実行'
    [will_restore_folder]='Nautilus を既定のフォルダーハンドラーに戻す'
    [will_remove_shortcuts]='%{path} から Strata のファイルマネージャー用キーバインドを削除'
    [will_purge]='%{path} のユーザーデータを削除'
    [dry_run_done]='ドライラン: 何も変更されていません。'
    [nothing]='%{path} に Strata はインストールされていません。'
    [package_managed]='%{path} はパッケージマネージャーによってインストールされています。代わりにパッケージマネージャーで削除してください。'
    [not_root]='uninstall.sh は sudo や root ではなく、自分のユーザーで実行してください。'
    [needs_terminal]='確認用のターミナルがありません。--yes を付けて再実行してください。'
    [read_failed]='確認を読み取れませんでした。'
    [confirm]='%{path} の Strata インストールを削除しますか？'
    [cancelled]='アンインストールを中止しました。何も変更されていません。'
    [removed]='Strata をアンインストールしました。'
    [kept_settings]='設定とユーザーデータは保持されています。削除するには --purge を付けて再実行してください。'
    [backups_kept]='Hyprland のキーバインドのバックアップは保持されています。'
    [folder_left]='既定のフォルダーハンドラーはまだ Strata を指しています。xdg-mime default <app>.desktop inode/directory で別のものを設定してください。'
    [binary_missing]='Strata のバイナリがないため、デスクトップ統合を元に戻せませんでした。'
    [integration_failed]='%{task} を元に戻せませんでした: %{detail}'
    [shortcuts_ambiguous]='%{path} のキーバインドブロックをスキップしました: Strata のマーカーがないか重複しています。'
    [unknown_option]='不明なオプション: %{option}'
    [home_missing]='HOME が設定されていません。'
  ) ;;
  pt-BR) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Não foi possível identificar %{path} como o gerenciador de arquivos Strata. Verifique a qual programa o arquivo pertence e mova-o ou renomeie-o antes de tentar novamente.'
    [usage_intro]='Remove a instalação do Strata criada pelo install.sh, incluindo a integração com a área de trabalho.'
    [yes_help]='Não pedir confirmação'
    [dry_run_help]='Mostrar o que seria removido sem alterar nada'
    [purge_help]='Excluir também configurações, estado e caches do Strata'
    [help_help]='Mostrar esta ajuda'
    [plan]='Plano de desinstalação'
    [will_remove]='Remover %{path}'
    [will_run]='Executar %{command}'
    [will_restore_folder]='Restaurar o Nautilus como gerenciador de pastas padrão'
    [will_remove_shortcuts]='Remover os atalhos do gerenciador de arquivos Strata de %{path}'
    [will_purge]='Excluir dados do usuário em %{path}'
    [dry_run_done]='Simulação: nada foi alterado.'
    [nothing]='Nada do Strata está instalado em %{path}.'
    [package_managed]='%{path} foi instalado por um gerenciador de pacotes. Remova-o com esse gerenciador.'
    [not_root]='Execute o uninstall.sh com seu usuário, não com sudo nem como root.'
    [needs_terminal]='Nenhum terminal disponível para confirmação; execute novamente com --yes.'
    [read_failed]='Não foi possível ler a confirmação.'
    [confirm]='Remover a instalação do Strata em %{path}?'
    [cancelled]='Desinstalação cancelada. Nada foi alterado.'
    [removed]='O Strata foi desinstalado.'
    [kept_settings]='Configurações e dados do usuário foram mantidos; execute novamente com --purge para excluí-los.'
    [backups_kept]='Os backups dos atalhos do Hyprland foram mantidos.'
    [folder_left]='O gerenciador de pastas padrão ainda aponta para o Strata; defina outro com xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='O binário do Strata está ausente, então a integração com a área de trabalho não pôde ser revertida.'
    [integration_failed]='Não foi possível reverter %{task}: %{detail}'
    [shortcuts_ambiguous]='Bloco de atalhos em %{path} ignorado: os marcadores do Strata estão ausentes ou duplicados.'
    [unknown_option]='Opção desconhecida: %{option}'
    [home_missing]='HOME não está definido.'
  ) ;;
  ko) UNINSTALLER_MESSAGES=(
    [binary_conflict]='%{path}이(가) Strata 파일 관리자인지 확인할 수 없습니다. 어떤 프로그램의 파일인지 확인하고 파일을 옮기거나 이름을 바꾼 후 다시 시도하세요.'
    [usage_intro]='install.sh가 만든 Strata 설치와 데스크톱 통합을 제거합니다.'
    [yes_help]='확인을 묻지 않음'
    [dry_run_help]='아무것도 변경하지 않고 제거될 항목 표시'
    [purge_help]='Strata 설정, 상태 및 캐시도 삭제'
    [help_help]='이 도움말 표시'
    [plan]='제거 계획'
    [will_remove]='%{path} 제거'
    [will_run]='%{command} 실행'
    [will_restore_folder]='Nautilus를 기본 폴더 처리기로 복원'
    [will_remove_shortcuts]='%{path}에서 Strata 파일 관리자 키 바인딩 제거'
    [will_purge]='%{path}의 사용자 데이터 삭제'
    [dry_run_done]='미리 보기: 변경된 내용이 없습니다.'
    [nothing]='%{path}에 Strata가 설치되어 있지 않습니다.'
    [package_managed]='%{path}는 패키지 관리자로 설치되었습니다. 대신 해당 패키지 관리자로 제거하세요.'
    [not_root]='uninstall.sh를 sudo나 root가 아닌 본인 사용자로 실행하세요.'
    [needs_terminal]='확인할 터미널이 없습니다. --yes를 붙여 다시 실행하세요.'
    [read_failed]='확인을 읽을 수 없습니다.'
    [confirm]='%{path}의 Strata 설치를 제거할까요?'
    [cancelled]='제거가 취소되었습니다. 변경된 내용이 없습니다.'
    [removed]='Strata가 제거되었습니다.'
    [kept_settings]='설정과 사용자 데이터는 유지되었습니다. 삭제하려면 --purge를 붙여 다시 실행하세요.'
    [backups_kept]='Hyprland 키 바인딩 백업은 유지되었습니다.'
    [folder_left]='기본 폴더 처리기가 아직 Strata를 가리킵니다. xdg-mime default <app>.desktop inode/directory로 다른 처리기를 설정하세요.'
    [binary_missing]='Strata 바이너리가 없어 데스크톱 통합을 되돌릴 수 없습니다.'
    [integration_failed]='%{task}을(를) 되돌릴 수 없습니다: %{detail}'
    [shortcuts_ambiguous]='%{path}의 키 바인딩 블록을 건너뛰었습니다: Strata 표시가 없거나 중복되어 있습니다.'
    [unknown_option]='알 수 없는 옵션: %{option}'
    [home_missing]='HOME이 설정되지 않았습니다.'
  ) ;;
  vi) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Không thể xác định %{path} có phải là trình quản lý tệp Strata hay không. Hãy kiểm tra tệp thuộc chương trình nào rồi di chuyển hoặc đổi tên tệp trước khi thử lại.'
    [usage_intro]='Gỡ bản cài Strata do install.sh tạo, bao gồm cả tích hợp môi trường làm việc.'
    [yes_help]='Không hỏi xác nhận'
    [dry_run_help]='Hiển thị những gì sẽ bị gỡ mà không thay đổi gì'
    [purge_help]='Xóa cả cài đặt, trạng thái và bộ nhớ đệm của Strata'
    [help_help]='Hiển thị trợ giúp này'
    [plan]='Kế hoạch gỡ cài đặt'
    [will_remove]='Gỡ %{path}'
    [will_run]='Chạy %{command}'
    [will_restore_folder]='Khôi phục Nautilus làm trình xử lý thư mục mặc định'
    [will_remove_shortcuts]='Gỡ phím tắt trình quản lý tệp Strata khỏi %{path}'
    [will_purge]='Xóa dữ liệu người dùng trong %{path}'
    [dry_run_done]='Chạy thử: không có gì bị thay đổi.'
    [nothing]='Không có gì của Strata được cài trong %{path}.'
    [package_managed]='%{path} được cài bằng trình quản lý gói. Hãy gỡ nó bằng trình quản lý gói đó.'
    [not_root]='Chạy uninstall.sh bằng người dùng của bạn, không dùng sudo hay root.'
    [needs_terminal]='Không có terminal để xác nhận; chạy lại với --yes.'
    [read_failed]='Không đọc được xác nhận.'
    [confirm]='Gỡ bản cài Strata trong %{path}?'
    [cancelled]='Đã hủy gỡ cài đặt. Không có gì bị thay đổi.'
    [removed]='Strata đã được gỡ cài đặt.'
    [kept_settings]='Cài đặt và dữ liệu người dùng được giữ lại; chạy lại với --purge để xóa.'
    [backups_kept]='Các bản sao lưu phím tắt Hyprland được giữ lại.'
    [folder_left]='Trình xử lý thư mục mặc định vẫn trỏ tới Strata; hãy đặt trình khác bằng xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='Thiếu tệp nhị phân Strata nên không thể hoàn tác tích hợp môi trường làm việc.'
    [integration_failed]='Không thể hoàn tác %{task}: %{detail}'
    [shortcuts_ambiguous]='Đã bỏ qua khối phím tắt trong %{path}: thiếu hoặc trùng dấu Strata.'
    [unknown_option]='Tùy chọn không xác định: %{option}'
    [home_missing]='HOME chưa được đặt.'
  ) ;;
  it) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Impossibile identificare %{path} come gestore di file Strata. Verifica a quale programma appartiene e spostalo o rinominalo prima di riprovare.'
    [usage_intro]='Rimuove l’installazione di Strata creata da install.sh, inclusa l’integrazione con il desktop.'
    [yes_help]='Non chiedere conferma'
    [dry_run_help]='Mostra cosa verrebbe rimosso senza modificare nulla'
    [purge_help]='Elimina anche impostazioni, stato e cache di Strata'
    [help_help]='Mostra questo aiuto'
    [plan]='Piano di disinstallazione'
    [will_remove]='Rimuovi %{path}'
    [will_run]='Esegui %{command}'
    [will_restore_folder]='Ripristina Nautilus come gestore di cartelle predefinito'
    [will_remove_shortcuts]='Rimuovi le scorciatoie del file manager Strata da %{path}'
    [will_purge]='Elimina i dati utente in %{path}'
    [dry_run_done]='Simulazione: non è stato modificato nulla.'
    [nothing]='Non c’è nulla di Strata installato in %{path}.'
    [package_managed]='%{path} è stato installato da un gestore di pacchetti. Rimuovilo con quel gestore.'
    [not_root]='Esegui uninstall.sh con il tuo utente, non con sudo né come root.'
    [needs_terminal]='Nessun terminale disponibile per la conferma; riesegui con --yes.'
    [read_failed]='Impossibile leggere la conferma.'
    [confirm]='Rimuovere l’installazione di Strata in %{path}?'
    [cancelled]='Disinstallazione annullata. Non è stato modificato nulla.'
    [removed]='Strata è stato disinstallato.'
    [kept_settings]='Impostazioni e dati utente sono stati conservati; riesegui con --purge per eliminarli.'
    [backups_kept]='I backup delle scorciatoie di Hyprland sono stati conservati.'
    [folder_left]='Il gestore di cartelle predefinito punta ancora a Strata; impostane un altro con xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='Manca il binario di Strata, quindi non è stato possibile annullare l’integrazione con il desktop.'
    [integration_failed]='Impossibile annullare %{task}: %{detail}'
    [shortcuts_ambiguous]='Blocco delle scorciatoie in %{path} saltato: i marcatori Strata mancano o sono duplicati.'
    [unknown_option]='Opzione sconosciuta: %{option}'
    [home_missing]='HOME non è impostata.'
  ) ;;
  tr) UNINSTALLER_MESSAGES=(
    [binary_conflict]='%{path} dosyasının Strata dosya yöneticisi olduğu doğrulanamadı. Hangi programa ait olduğunu kontrol edin ve yeniden denemeden önce dosyayı taşıyın veya yeniden adlandırın.'
    [usage_intro]='install.sh tarafından oluşturulan Strata kurulumunu masaüstü bütünleştirmesiyle birlikte kaldırır.'
    [yes_help]='Onay isteme'
    [dry_run_help]='Hiçbir şeyi değiştirmeden nelerin kaldırılacağını göster'
    [purge_help]='Strata ayarlarını, durumunu ve önbelleklerini de sil'
    [help_help]='Bu yardımı göster'
    [plan]='Kaldırma planı'
    [will_remove]='%{path} kaldırılacak'
    [will_run]='%{command} çalıştırılacak'
    [will_restore_folder]='Nautilus varsayılan klasör işleyicisi olarak geri yüklensin'
    [will_remove_shortcuts]='Strata dosya yöneticisi kısayolları %{path} dosyasından kaldırılsın'
    [will_purge]='%{path} içindeki kullanıcı verileri silinsin'
    [dry_run_done]='Deneme: hiçbir şey değiştirilmedi.'
    [nothing]='%{path} içinde Strata’dan hiçbir şey kurulu değil.'
    [package_managed]='%{path} bir paket yöneticisi tarafından kurulmuş. Bunun yerine o paket yöneticisiyle kaldırın.'
    [not_root]='uninstall.sh betiğini sudo veya root olarak değil, kendi kullanıcınızla çalıştırın.'
    [needs_terminal]='Onay için terminal yok; --yes ile yeniden çalıştırın.'
    [read_failed]='Onay okunamadı.'
    [confirm]='%{path} içindeki Strata kurulumu kaldırılsın mı?'
    [cancelled]='Kaldırma iptal edildi. Hiçbir şey değiştirilmedi.'
    [removed]='Strata kaldırıldı.'
    [kept_settings]='Ayarlar ve kullanıcı verileri korundu; silmek için --purge ile yeniden çalıştırın.'
    [backups_kept]='Hyprland kısayol yedekleri korundu.'
    [folder_left]='Varsayılan klasör işleyicisi hâlâ Strata’yı gösteriyor; xdg-mime default <app>.desktop inode/directory ile başka bir tane ayarlayın.'
    [binary_missing]='Strata ikili dosyası eksik olduğundan masaüstü bütünleştirmesi geri alınamadı.'
    [integration_failed]='%{task} geri alınamadı: %{detail}'
    [shortcuts_ambiguous]='%{path} içindeki kısayol bloğu atlandı: Strata işaretleri eksik veya yinelenmiş.'
    [unknown_option]='Bilinmeyen seçenek: %{option}'
    [home_missing]='HOME ayarlanmamış.'
  ) ;;
  ru) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Не удалось определить, является ли %{path} файловым менеджером Strata. Проверьте, какой программе принадлежит файл, и переместите или переименуйте его перед повторной попыткой.'
    [usage_intro]='Удаляет установку Strata, созданную install.sh, включая интеграцию с рабочим столом.'
    [yes_help]='Не запрашивать подтверждение'
    [dry_run_help]='Показать, что будет удалено, ничего не меняя'
    [purge_help]='Также удалить настройки, состояние и кеши Strata'
    [help_help]='Показать эту справку'
    [plan]='План удаления'
    [will_remove]='Удалить %{path}'
    [will_run]='Выполнить %{command}'
    [will_restore_folder]='Восстановить Nautilus как обработчик папок по умолчанию'
    [will_remove_shortcuts]='Удалить горячие клавиши файлового менеджера Strata из %{path}'
    [will_purge]='Удалить пользовательские данные в %{path}'
    [dry_run_done]='Пробный запуск: ничего не изменено.'
    [nothing]='В %{path} ничего от Strata не установлено.'
    [package_managed]='%{path} установлен менеджером пакетов. Удалите его с его помощью.'
    [not_root]='Запускайте uninstall.sh от своего пользователя, а не через sudo или root.'
    [needs_terminal]='Нет терминала для подтверждения; запустите снова с --yes.'
    [read_failed]='Не удалось прочитать подтверждение.'
    [confirm]='Удалить установку Strata в %{path}?'
    [cancelled]='Удаление отменено. Ничего не изменено.'
    [removed]='Strata удалена.'
    [kept_settings]='Настройки и пользовательские данные сохранены; запустите снова с --purge, чтобы удалить их.'
    [backups_kept]='Резервные копии горячих клавиш Hyprland сохранены.'
    [folder_left]='Обработчик папок по умолчанию всё ещё указывает на Strata; назначьте другой с помощью xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='Двоичный файл Strata отсутствует, поэтому интеграцию с рабочим столом не удалось отменить.'
    [integration_failed]='Не удалось отменить %{task}: %{detail}'
    [shortcuts_ambiguous]='Блок горячих клавиш в %{path} пропущен: маркеры Strata отсутствуют или повторяются.'
    [unknown_option]='Неизвестный параметр: %{option}'
    [home_missing]='HOME не задана.'
  ) ;;
  zh-CN) UNINSTALLER_MESSAGES=(
    [binary_conflict]='无法确认 %{path} 是否为 Strata 文件管理器。请检查该文件属于哪个程序，移动或重命名后再试。'
    [usage_intro]='移除由 install.sh 创建的 Strata 安装及其桌面集成。'
    [yes_help]='不再询问确认'
    [dry_run_help]='只显示将移除的内容，不做任何更改'
    [purge_help]='同时删除 Strata 的设置、状态和缓存'
    [help_help]='显示此帮助'
    [plan]='卸载计划'
    [will_remove]='移除 %{path}'
    [will_run]='运行 %{command}'
    [will_restore_folder]='将 Nautilus 恢复为默认文件夹处理程序'
    [will_remove_shortcuts]='从 %{path} 移除 Strata 文件管理器快捷键'
    [will_purge]='删除 %{path} 中的用户数据'
    [dry_run_done]='试运行：未做任何更改。'
    [nothing]='%{path} 中没有安装 Strata。'
    [package_managed]='%{path} 由包管理器安装。请改用包管理器移除它。'
    [not_root]='请以您自己的用户身份运行 uninstall.sh，不要使用 sudo 或 root。'
    [needs_terminal]='没有可用于确认的终端；请加上 --yes 重新运行。'
    [read_failed]='无法读取确认。'
    [confirm]='要移除 %{path} 中的 Strata 安装吗？'
    [cancelled]='已取消卸载。未做任何更改。'
    [removed]='Strata 已卸载。'
    [kept_settings]='设置和用户数据已保留；如需删除，请加上 --purge 重新运行。'
    [backups_kept]='Hyprland 快捷键备份已保留。'
    [folder_left]='默认文件夹处理程序仍指向 Strata；请使用 xdg-mime default <app>.desktop inode/directory 设置其他处理程序。'
    [binary_missing]='缺少 Strata 二进制文件，因此无法还原桌面集成。'
    [integration_failed]='无法还原 %{task}：%{detail}'
    [shortcuts_ambiguous]='已跳过 %{path} 中的快捷键块：Strata 标记缺失或重复。'
    [unknown_option]='未知选项：%{option}'
    [home_missing]='未设置 HOME。'
  ) ;;
  zh-TW) UNINSTALLER_MESSAGES=(
    [binary_conflict]='無法確認 %{path} 是否為 Strata 檔案管理員。請檢查該檔案屬於哪個程式，移動或重新命名後再試。'
    [usage_intro]='移除由 install.sh 建立的 Strata 安裝及其桌面整合。'
    [yes_help]='不再詢問確認'
    [dry_run_help]='只顯示將移除的內容，不做任何變更'
    [purge_help]='同時刪除 Strata 的設定、狀態與快取'
    [help_help]='顯示此說明'
    [plan]='解除安裝計畫'
    [will_remove]='移除 %{path}'
    [will_run]='執行 %{command}'
    [will_restore_folder]='將 Nautilus 還原為預設資料夾處理程式'
    [will_remove_shortcuts]='從 %{path} 移除 Strata 檔案管理員快速鍵'
    [will_purge]='刪除 %{path} 中的使用者資料'
    [dry_run_done]='試執行：未做任何變更。'
    [nothing]='%{path} 中沒有安裝 Strata。'
    [package_managed]='%{path} 由套件管理員安裝。請改用套件管理員移除它。'
    [not_root]='請以您自己的使用者身分執行 uninstall.sh，不要使用 sudo 或 root。'
    [needs_terminal]='沒有可用於確認的終端機；請加上 --yes 重新執行。'
    [read_failed]='無法讀取確認。'
    [confirm]='要移除 %{path} 中的 Strata 安裝嗎？'
    [cancelled]='已取消解除安裝。未做任何變更。'
    [removed]='Strata 已解除安裝。'
    [kept_settings]='設定與使用者資料已保留；如需刪除，請加上 --purge 重新執行。'
    [backups_kept]='Hyprland 快速鍵備份已保留。'
    [folder_left]='預設資料夾處理程式仍指向 Strata；請使用 xdg-mime default <app>.desktop inode/directory 設定其他處理程式。'
    [binary_missing]='缺少 Strata 二進位檔，因此無法還原桌面整合。'
    [integration_failed]='無法還原 %{task}：%{detail}'
    [shortcuts_ambiguous]='已略過 %{path} 中的快速鍵區塊：Strata 標記缺失或重複。'
    [unknown_option]='未知選項：%{option}'
    [home_missing]='未設定 HOME。'
  ) ;;
  pl) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Nie można potwierdzić, że %{path} to menedżer plików Strata. Sprawdź, do którego programu należy ten plik, i przenieś go lub zmień jego nazwę przed ponowną próbą.'
    [usage_intro]='Usuwa instalację Straty utworzoną przez install.sh, w tym jej integrację ze środowiskiem graficznym.'
    [yes_help]='Nie pytaj o potwierdzenie'
    [dry_run_help]='Pokaż, co zostałoby usunięte, bez wprowadzania zmian'
    [purge_help]='Usuń również ustawienia, stan i pamięć podręczną Straty'
    [help_help]='Pokaż tę pomoc'
    [plan]='Plan dezinstalacji'
    [will_remove]='Usuń %{path}'
    [will_run]='Uruchom %{command}'
    [will_restore_folder]='Przywróć Nautilusa jako domyślny menedżer plików'
    [will_remove_shortcuts]='Usuń skróty klawiaturowe menedżera plików Strata z %{path}'
    [will_purge]='Usuń dane użytkownika w %{path}'
    [dry_run_done]='Przebieg próbny: niczego nie zmieniono.'
    [nothing]='W %{path} nie zainstalowano żadnych składników Straty.'
    [package_managed]='%{path} zainstalowano za pomocą menedżera pakietów. Usuń go za pomocą tego menedżera pakietów.'
    [not_root]='Uruchom uninstall.sh jako zwykły użytkownik, a nie przez sudo ani jako root.'
    [needs_terminal]='Brak terminala do potwierdzenia; uruchom ponownie z opcją --yes.'
    [read_failed]='Nie można odczytać potwierdzenia.'
    [confirm]='Usunąć instalację Straty w %{path}?'
    [cancelled]='Dezinstalacja anulowana. Nie wprowadzono żadnych zmian.'
    [removed]='Strata została odinstalowana.'
    [kept_settings]='Zachowano ustawienia i dane użytkownika; aby je usunąć, uruchom ponownie z opcją --purge.'
    [backups_kept]='Zachowano kopie zapasowe skrótów Hyprland.'
    [folder_left]='Domyślnym menedżerem plików nadal jest Strata; ustaw inny poleceniem xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='Brak pliku wykonywalnego Straty, więc nie można cofnąć integracji ze środowiskiem graficznym.'
    [integration_failed]='Nie można cofnąć zmian (%{task}): %{detail}'
    [shortcuts_ambiguous]='Pominięto blok skrótów klawiaturowych w %{path}: brak znaczników Strata lub występują one wielokrotnie.'
    [unknown_option]='Nieznana opcja: %{option}'
    [home_missing]='Zmienna HOME nie jest ustawiona.'
  ) ;;
  sv) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Det går inte att identifiera %{path} som filhanteraren Strata. Kontrollera vad som äger filen och flytta eller byt namn på den innan du försöker igen.'
    [usage_intro]='Tar bort den installation av Strata som skapades av install.sh, inklusive skrivbordsintegreringen.'
    [yes_help]='Fråga inte om bekräftelse'
    [dry_run_help]='Visa vad som skulle tas bort utan att ändra något'
    [purge_help]='Ta även bort inställningar, tillstånd och cacheminnen för Strata'
    [help_help]='Visa den här hjälpen'
    [plan]=Avinstallationsplan
    [will_remove]='Ta bort %{path}'
    [will_run]='Kör %{command}'
    [will_restore_folder]='Återställ Nautilus som standardfilhanterare'
    [will_remove_shortcuts]='Ta bort kortkommandon för filhanteraren Strata från %{path}'
    [will_purge]='Ta bort användardata i %{path}'
    [dry_run_done]='Testkörning: inget ändrades.'
    [nothing]='Inget från Strata är installerat i %{path}.'
    [package_managed]='%{path} installerades via en pakethanterare. Ta bort det med din pakethanterare i stället.'
    [not_root]='Kör uninstall.sh som din vanliga användare, inte med sudo eller som root.'
    [needs_terminal]='Ingen terminal är tillgänglig för bekräftelse; kör igen med --yes.'
    [read_failed]='Kunde inte läsa bekräftelsen.'
    [confirm]='Ta bort installationen av Strata i %{path}?'
    [cancelled]='Avinstallationen avbröts. Inga ändringar gjordes.'
    [removed]='Strata har avinstallerats.'
    [kept_settings]='Inställningar och användardata behölls; kör igen med --purge för att ta bort dem.'
    [backups_kept]='Säkerhetskopior av Hyprland-kortkommandon behölls.'
    [folder_left]='Standardfilhanteraren pekar fortfarande på Strata; välj en annan med xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='Programfilen för Strata saknas, så skrivbordsintegreringen kunde inte återställas.'
    [integration_failed]='Kunde inte återställa %{task}: %{detail}'
    [shortcuts_ambiguous]='Hoppade över kortkommandoblocket i %{path}: Strata-markeringarna saknas eller förekommer flera gånger.'
    [unknown_option]='Okänd flagga: %{option}'
    [home_missing]='HOME är inte inställt.'
  ) ;;
  cs) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Soubor %{path} se nepodařilo rozpoznat jako správce souborů Strata. Než to zkusíte znovu, zjistěte, komu patří, a přesuňte ho nebo přejmenujte.'
    [usage_intro]='Odebere instalaci aplikace Strata vytvořenou skriptem install.sh, včetně integrace s prostředím.'
    [yes_help]='Neptat se na potvrzení'
    [dry_run_help]='Ukázat, co by se odebralo, a nic neměnit'
    [purge_help]='Smazat i nastavení, stav a mezipaměti aplikace Strata'
    [help_help]='Zobrazit tuto nápovědu'
    [plan]='Plán odinstalace'
    [will_remove]='Odebrat %{path}'
    [will_run]='Spustit %{command}'
    [will_restore_folder]='Obnovit Nautilus jako výchozí aplikaci pro složky'
    [will_remove_shortcuts]='Odebrat z %{path} klávesové zkratky správce souborů Strata'
    [will_purge]='Smazat uživatelská data v %{path}'
    [dry_run_done]='Zkušební běh: nic se nezměnilo.'
    [nothing]='V %{path} není z aplikace Strata nic nainstalováno.'
    [package_managed]='Soubor %{path} nainstaloval správce balíčků. Odeberte ho pomocí něj.'
    [not_root]='Spusťte uninstall.sh pod svým uživatelem, ne přes sudo ani jako root.'
    [needs_terminal]='K potvrzení není k dispozici terminál; spusťte znovu s --yes.'
    [read_failed]='Potvrzení se nepodařilo načíst.'
    [confirm]='Odebrat instalaci aplikace Strata v %{path}?'
    [cancelled]='Odinstalace byla zrušena. Nic se nezměnilo.'
    [removed]='Strata byla odinstalována.'
    [kept_settings]='Nastavení a uživatelská data zůstala zachována; smažete je spuštěním s --purge.'
    [backups_kept]='Zálohy klávesových zkratek Hyprlandu zůstaly zachovány.'
    [folder_left]='Výchozí aplikací pro složky je stále Strata; jinou nastavíte příkazem xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='Program Strata chybí, takže integraci s prostředím nešlo vrátit zpět.'
    [integration_failed]='%{task} se nepodařilo vrátit zpět: %{detail}'
    [shortcuts_ambiguous]='Blok klávesových zkratek v %{path} byl vynechán: značky aplikace Strata chybějí nebo jsou zdvojené.'
    [unknown_option]='Neznámá volba: %{option}'
    [home_missing]='Proměnná HOME není nastavena.'
  ) ;;
  uk) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Не вдалося розпізнати %{path} як файловий менеджер Strata. З'"'"'ясуйте, чий це файл, і перемістіть або перейменуйте його, перш ніж спробувати ще раз.'
    [usage_intro]='Вилучити встановлення Strata, створене install.sh, разом з інтеграцією зі стільницею.'
    [yes_help]='Не запитувати підтвердження'
    [dry_run_help]='Показати, що буде вилучено, нічого не змінюючи'
    [purge_help]='Також вилучити налаштування, стан і кеші Strata'
    [help_help]='Показати цю довідку'
    [plan]='План вилучення'
    [will_remove]='Вилучити %{path}'
    [will_run]='Виконати %{command}'
    [will_restore_folder]='Повернути Nautilus як типову програму для тек'
    [will_remove_shortcuts]='Вилучити сполучення клавіш файлового менеджера Strata з %{path}'
    [will_purge]='Вилучити дані користувача в %{path}'
    [dry_run_done]='Пробний запуск: нічого не змінено.'
    [nothing]='У %{path} нічого зі Strata не встановлено.'
    [package_managed]='%{path} встановлено менеджером пакунків. Вилучіть його через менеджер пакунків.'
    [not_root]='Запускайте uninstall.sh від свого імені, а не через sudo чи як root.'
    [needs_terminal]='Немає термінала для підтвердження; запустіть ще раз із --yes.'
    [read_failed]='Не вдалося прочитати підтвердження.'
    [confirm]='Вилучити встановлення Strata в %{path}?'
    [cancelled]='Вилучення скасовано. Нічого не змінено.'
    [removed]='Strata вилучено.'
    [kept_settings]='Налаштування та дані користувача збережено; запустіть ще раз із --purge, щоб вилучити їх.'
    [backups_kept]='Резервні копії сполучень клавіш Hyprland збережено.'
    [folder_left]='Типовою програмою для тек лишається Strata; встановіть іншу командою xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='Немає виконуваного файлу Strata, тому інтеграцію зі стільницею не вдалося скасувати.'
    [integration_failed]='Не вдалося скасувати %{task}: %{detail}'
    [shortcuts_ambiguous]='Блок сполучень клавіш у %{path} пропущено: позначок Strata немає або вони повторюються.'
    [unknown_option]='Невідомий параметр: %{option}'
    [home_missing]='Змінну HOME не встановлено.'
  ) ;;
  nl) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Kan %{path} niet herkennen als het bestandsbeheer Strata. Ga na waar het bij hoort en verplaats of hernoem het voordat je het opnieuw probeert.'
    [usage_intro]='Verwijder de Strata-installatie die met install.sh is gemaakt, inclusief de bureaubladintegratie.'
    [yes_help]='Niet om bevestiging vragen'
    [dry_run_help]='Tonen wat zou worden verwijderd zonder iets te wijzigen'
    [purge_help]='Ook instellingen, status en caches van Strata verwijderen'
    [help_help]='Deze hulp tonen'
    [plan]=Verwijderingsplan
    [will_remove]='%{path} verwijderen'
    [will_run]='%{command} uitvoeren'
    [will_restore_folder]='Nautilus weer als standaard voor mappen instellen'
    [will_remove_shortcuts]='Strata-sneltoetsen voor bestandsbeheer uit %{path} verwijderen'
    [will_purge]='Gebruikersgegevens in %{path} verwijderen'
    [dry_run_done]='Proefronde: er is niets gewijzigd.'
    [nothing]='Er is niets van Strata geïnstalleerd in %{path}.'
    [package_managed]='%{path} is door een pakketbeheerder geïnstalleerd. Verwijder het via je pakketbeheerder.'
    [not_root]='Voer uninstall.sh uit als je eigen gebruiker, niet met sudo of als root.'
    [needs_terminal]='Er is geen terminal beschikbaar voor de bevestiging; voer opnieuw uit met --yes.'
    [read_failed]='De bevestiging kon niet worden gelezen.'
    [confirm]='De Strata-installatie in %{path} verwijderen?'
    [cancelled]='Verwijderen geannuleerd. Er is niets gewijzigd.'
    [removed]='Strata is verwijderd.'
    [kept_settings]='Instellingen en gebruikersgegevens zijn bewaard; voer opnieuw uit met --purge om ze te verwijderen.'
    [backups_kept]='Back-ups van de Hyprland-sneltoetsen zijn bewaard.'
    [folder_left]='De standaardtoepassing voor mappen is nog Strata; stel een andere in met xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='Het programma Strata ontbreekt, dus de bureaubladintegratie kon niet worden teruggedraaid.'
    [integration_failed]='Kan %{task} niet terugdraaien: %{detail}'
    [shortcuts_ambiguous]='Het blok met sneltoetsen in %{path} is overgeslagen: de Strata-markeringen ontbreken of zijn dubbel.'
    [unknown_option]='Onbekende optie: %{option}'
    [home_missing]='HOME is niet ingesteld.'
  ) ;;
  pt-PT) UNINSTALLER_MESSAGES=(
    [binary_conflict]='Não foi possível identificar %{path} como o gestor de ficheiros Strata. Verifique a que programa pertence o ficheiro e mova-o ou mude-lhe o nome antes de tentar novamente.'
    [usage_intro]='Remove a instalação do Strata criada pelo install.sh, incluindo a integração com o ambiente de trabalho.'
    [yes_help]='Não pedir confirmação'
    [dry_run_help]='Mostrar o que seria removido sem alterar nada'
    [purge_help]='Eliminar também as definições, o estado e as caches do Strata'
    [help_help]='Mostrar esta ajuda'
    [plan]='Plano de desinstalação'
    [will_remove]='Remover %{path}'
    [will_run]='Executar %{command}'
    [will_restore_folder]='Repor o Nautilus como gestor de pastas predefinido'
    [will_remove_shortcuts]='Remover os atalhos do gestor de ficheiros Strata de %{path}'
    [will_purge]='Eliminar os dados do utilizador em %{path}'
    [dry_run_done]='Simulação: nada foi alterado.'
    [nothing]='Nada do Strata está instalado em %{path}.'
    [package_managed]='%{path} foi instalado por um gestor de pacotes. Remova-o com esse gestor.'
    [not_root]='Execute o uninstall.sh com o seu utilizador, não com sudo nem como root.'
    [needs_terminal]='Não há nenhum terminal disponível para confirmação; execute novamente com --yes.'
    [read_failed]='Não foi possível ler a confirmação.'
    [confirm]='Remover a instalação do Strata em %{path}?'
    [cancelled]='Desinstalação cancelada. Nada foi alterado.'
    [removed]='O Strata foi desinstalado.'
    [kept_settings]='As definições e os dados do utilizador foram mantidos; execute novamente com --purge para os eliminar.'
    [backups_kept]='As cópias de segurança dos atalhos do Hyprland foram mantidas.'
    [folder_left]='O gestor de pastas predefinido ainda aponta para o Strata; defina outro com xdg-mime default <app>.desktop inode/directory.'
    [binary_missing]='Falta o binário do Strata, por isso não foi possível reverter a integração com o ambiente de trabalho.'
    [integration_failed]='Não foi possível reverter %{task}: %{detail}'
    [shortcuts_ambiguous]='Bloco de atalhos em %{path} ignorado: os marcadores do Strata estão em falta ou duplicados.'
    [unknown_option]='Opção desconhecida: %{option}'
    [home_missing]='HOME não está definido.'
  ) ;;
esac
# uninstaller-translations:end

text() {
  local message=${UNINSTALLER_MESSAGES[$1]:-$1} argument name value
  shift
  for argument in "$@"; do
    name=${argument%%=*}
    value=${argument#*=}
    message=${message//"%{$name}"/"$value"}
  done
  printf '%s' "$message"
}

setup_terminal() {
  if [[ -t 1 && -t 2 && ${TERM:-dumb} != dumb && -z ${NO_COLOR:-} ]]; then
    COLOR_RESET=$'\033[0m' COLOR_BOLD=$'\033[1m' COLOR_DIM=$'\033[2m'
    COLOR_ACCENT=$'\033[36m' COLOR_SUCCESS=$'\033[32m'
    COLOR_WARNING=$'\033[33m' COLOR_ERROR=$'\033[31m'
  fi
}

info() {
  printf '  %s✓%s  %s\n' "$COLOR_SUCCESS" "$COLOR_RESET" "$*"
}

note() {
  printf '  %s!%s  %s\n' "$COLOR_WARNING" "$COLOR_RESET" "$*" >&2
}

die() {
  printf '  %s×%s  %s\n' "$COLOR_ERROR" "$COLOR_RESET" "$*" >&2
  exit 1
}

section() {
  printf '\n  %s%s%s%s\n\n' "$COLOR_ACCENT" "$COLOR_BOLD" "$*" "$COLOR_RESET"
}

say() {
  printf '  %s-%s  %s\n' "$COLOR_DIM" "$COLOR_RESET" "$*"
}

usage() {
  cat <<EOF
Usage: uninstall.sh [options]

$(text usage_intro)

Options:
  --yes                         $(text yes_help)
  --dry-run                     $(text dry_run_help)
  --purge                       $(text purge_help)
  -h, --help                    $(text help_help)
EOF
}

parse_args() {
  while (($# > 0)); do
    case $1 in
      --yes) ASSUME_YES=yes ;;
      --dry-run) DRY_RUN=yes ;;
      --purge) PURGE=yes ;;
      -h | --help) usage; exit 0 ;;
      *) die "$(text unknown_option "option=$1")" ;;
    esac
    shift
  done
}

# Released binaries embed both desktop identifiers. Never run a command to identify it.
check_binary_path() {
  local magic LC_ALL=C
  [[ -e $BIN_PATH || -L $BIN_PATH ]] || return 0
  [[ ! -L $BIN_PATH && -f $BIN_PATH && -O $BIN_PATH && -x $BIN_PATH ]] \
    && IFS= read -r -N4 magic <"$BIN_PATH" && [[ $magic == $'\x7fELF' ]] \
    && grep -aFq -- "$APP_ID.FileManager1.service" "$BIN_PATH" \
    && grep -aFq -- "$APP_ID.FileChooser" "$BIN_PATH" \
    || die "$(text binary_conflict "path=$BIN_PATH")"
}

# Prints the path of a package-managed Strata binary; installs owned by pacman,
# dnf/rpm, or Nix carry an install-source marker or belong to the package DB.
package_managed_path() {
  local path
  path=$(command -v strata 2>/dev/null) || return 1
  [[ $path != "$BIN_PATH" ]] || return 1
  if [[ -r ${path%/bin/strata}/share/strata/install-source.toml ]]; then
    printf '%s' "$path"
    return 0
  fi
  if command -v pacman >/dev/null 2>&1 && pacman -Qo "$path" >/dev/null 2>&1; then
    printf '%s' "$path"
    return 0
  fi
  if command -v rpm >/dev/null 2>&1 && rpm -qf "$path" >/dev/null 2>&1; then
    printf '%s' "$path"
    return 0
  fi
  if [[ $path == /nix/store/* ]]; then
    printf '%s' "$path"
    return 0
  fi
  return 1
}

find_shortcuts() {
  local path prefix
  SHORTCUT_PATH=""
  SHORTCUT_START=""
  SHORTCUT_END=""
  # install.sh always writes under ~/.config even when XDG_CONFIG_HOME is set.
  for path in "$HOME/.config/hypr/bindings.lua" "$HOME/.config/hypr/bindings.conf" \
    "$CONFIG_HOME/hypr/bindings.lua" "$CONFIG_HOME/hypr/bindings.conf"; do
    [[ -f $path ]] || continue
    prefix='#'
    [[ $path != *.lua ]] || prefix='--'
    if grep -qF -- "$prefix strata-installer: file-manager start" "$path"; then
      SHORTCUT_PATH=$path
      SHORTCUT_START="$prefix strata-installer: file-manager start"
      SHORTCUT_END="$prefix strata-installer: file-manager end"
      return 0
    fi
  done
  return 1
}

portal_installed() {
  [[ -e $DATA_HOME/strata/portal-install/state.toml \
    || -e $DATA_HOME/xdg-desktop-portal/portals/strata.portal ]]
}

udiskie_installed() {
  [[ -e $DATA_HOME/strata/udiskie-install/state.toml ]]
}

folder_is_strata() {
  command -v xdg-mime >/dev/null 2>&1 || return 1
  [[ $(timeout 5 xdg-mime query default inode/directory 2>/dev/null) == "$DESKTOP_ID" ]]
}

# A regular file reached through no link at or below its strata directory.
purgeable() {
  local path=$1
  [[ -f $path ]] || return 1
  while [[ ${path##*/} != strata ]]; do
    [[ ! -L $path ]] || return 1
    path=${path%/*}
  done
  [[ ! -L $path ]]
}

# Other applications also use the strata directories. Plan only our individual files.
plan_purge() {
  local path
  for path in \
    "$CONFIG_HOME/strata/"{settings.toml,plugins.toml,tabs.toml,overrides.toml,portal-opt-in-v1} \
    "$DATA_HOME/strata/"{letter-bookmarks.json,recent-apps.toml,file-manager-install/state.toml} \
    "$STATE_HOME/strata/"{folder-views.toml,navigation-history.json,chooser-last-folders.toml} \
    "$CACHE_HOME/strata/"{update-check.toml,release-notes.toml}; do
    if purgeable "$path"; then
      purge_files+=("$path")
    fi
  done
}

installed_anything() {
  [[ -e $BIN_PATH || -d $PLUGINS_DIR || -e $DESKTOP_FILE || -e $ICON_FILE || -e $SERVICE_FILE ]] && return 0
  find_shortcuts && return 0
  portal_installed && return 0
  udiskie_installed && return 0
  ((${#purge_files[@]} > 0))
}

show_plan() {
  section "$(text plan)"
  [[ ! -e $BIN_PATH ]] || say "$(text will_remove "path=$BIN_PATH")"
  if [[ -x $BIN_PATH ]]; then
    if portal_installed; then say "$(text will_run "command=$BIN_PATH --uninstall-portal")"; fi
    if udiskie_installed; then say "$(text will_run "command=$BIN_PATH --uninstall-udiskie-unlock")"; fi
  fi
  [[ ! -d $PLUGINS_DIR ]] || say "$(text will_remove "path=$PLUGINS_DIR")"
  [[ ! -e $DESKTOP_FILE ]] || say "$(text will_remove "path=$DESKTOP_FILE")"
  [[ ! -e $ICON_FILE ]] || say "$(text will_remove "path=$ICON_FILE")"
  [[ ! -e $SERVICE_FILE ]] || say "$(text will_remove "path=$SERVICE_FILE")"
  if folder_is_strata && command -v nautilus >/dev/null 2>&1; then
    say "$(text will_restore_folder)"
  fi
  if find_shortcuts; then say "$(text will_remove_shortcuts "path=$SHORTCUT_PATH")"; fi
  local path
  for path in "${purge_files[@]}"; do
    say "$(text will_purge "path=$path")"
  done
}

confirm() {
  local answer
  [[ $ASSUME_YES == yes ]] && return 0
  : >/dev/tty 2>/dev/null || die "$(text needs_terminal)"
  printf '%s [y/N] ' "$(text confirm "path=$HOME")" >/dev/tty
  IFS= read -r answer </dev/tty || die "$(text read_failed)"
  [[ $answer == [Yy] || $answer == [Yy][Ee][Ss] ]]
}

revert_integration() {
  local command=$1 detail
  check_binary_path
  [[ -x $BIN_PATH ]] || return 0
  if ! detail=$("$BIN_PATH" "$command" 2>&1); then
    die "$(text integration_failed "task=$BIN_PATH $command" "detail=$detail")"
  fi
  [[ -z $detail ]] || printf '%s\n' "$detail"
}

restore_folder_handler() {
  folder_is_strata || return 0
  if command -v nautilus >/dev/null 2>&1; then
    if timeout 5 xdg-mime default org.gnome.Nautilus.desktop inode/directory >/dev/null 2>&1 \
      && ! folder_is_strata; then
      info "$DESKTOP_ID -> org.gnome.Nautilus.desktop"
      return 0
    fi
  fi
  note "$(text folder_left)"
}

remove_shortcuts() {
  find_shortcuts || return 0
  local start_line end_line staged
  if [[ $(grep -cF -- "$SHORTCUT_START" "$SHORTCUT_PATH") -ne 1 \
    || $(grep -cF -- "$SHORTCUT_END" "$SHORTCUT_PATH") -ne 1 ]]; then
    note "$(text shortcuts_ambiguous "path=$SHORTCUT_PATH")"
    return 0
  fi
  start_line=$(grep -nF -- "$SHORTCUT_START" "$SHORTCUT_PATH" | cut -d: -f1)
  end_line=$(grep -nF -- "$SHORTCUT_END" "$SHORTCUT_PATH" | cut -d: -f1)
  if ((end_line <= start_line)); then
    note "$(text shortcuts_ambiguous "path=$SHORTCUT_PATH")"
    return 0
  fi
  staged=$(mktemp) || die "$(text shortcuts_ambiguous "path=$SHORTCUT_PATH")"
  awk -v start="$start_line" -v end="$end_line" 'NR < start || NR > end' "$SHORTCUT_PATH" >"$staged"
  # Preserve the inode and mode: Hyprland watches this file.
  cat "$staged" >"$SHORTCUT_PATH"
  rm -f -- "$staged"
  info "$SHORTCUT_PATH"
}

refresh_desktop_caches() {
  if [[ -d $DATA_HOME/applications ]] && command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$DATA_HOME/applications" >/dev/null 2>&1 || true
  fi
  if [[ -d $DATA_HOME/icons/hicolor ]] && command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -qtf "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
  fi
}

reload_dbus() {
  command -v gdbus >/dev/null 2>&1 || return 0
  timeout 5 gdbus call --session --timeout 5 \
    --dest org.freedesktop.DBus \
    --object-path /org/freedesktop/DBus \
    --method org.freedesktop.DBus.ReloadConfig >/dev/null 2>&1 || true
}

remove_files() {
  local path
  for path in "$DESKTOP_FILE" "$ICON_FILE" "$SERVICE_FILE"; do
    [[ ! -e $path ]] || rm -f -- "$path"
  done
  if [[ -d $PLUGINS_DIR ]]; then
    rm -rf -- "$PLUGINS_DIR"
    rmdir -- "${PLUGINS_DIR%/*}" 2>/dev/null || true
  fi
  refresh_desktop_caches
  if [[ ! -e $SERVICE_FILE ]]; then reload_dbus; fi
}

purge_user_data() {
  local path directory
  for path in "${purge_files[@]}"; do
    purgeable "$path" || continue
    rm -f -- "$path"
    directory=${path%/*}
    while rmdir -- "$directory" 2>/dev/null && [[ ${directory##*/} != strata ]]; do
      directory=${directory%/*}
    done
  done
}

main() {
  local managed backup
  local -a purge_files=()
  parse_args "$@"
  [[ -n ${HOME:-} ]] || die "$(text home_missing)"
  [[ $EUID -ne 0 ]] || die "$(text not_root)"
  BIN_PATH=$HOME/.local/bin/strata
  # install.sh puts bundled plugins beside the binary's prefix, wherever XDG_DATA_HOME points.
  PLUGINS_DIR=${BIN_PATH%/bin/strata}/share/strata/plugins
  DATA_HOME=${XDG_DATA_HOME:-$HOME/.local/share}
  CONFIG_HOME=${XDG_CONFIG_HOME:-$HOME/.config}
  STATE_HOME=${XDG_STATE_HOME:-$HOME/.local/state}
  CACHE_HOME=${XDG_CACHE_HOME:-$HOME/.cache}
  DESKTOP_FILE=$DATA_HOME/applications/$DESKTOP_ID
  ICON_FILE=$DATA_HOME/icons/hicolor/scalable/apps/$APP_ID.svg
  SERVICE_FILE=$DATA_HOME/dbus-1/services/$FILE_MANAGER_SERVICE

  setup_terminal
  if managed=$(package_managed_path); then
    die "$(text package_managed "path=$managed")"
  fi
  check_binary_path
  if [[ $PURGE == yes ]]; then plan_purge; fi
  if ! installed_anything; then
    info "$(text nothing "path=$HOME")"
    return 0
  fi

  show_plan
  if [[ $DRY_RUN == yes ]]; then
    printf '\n  %s\n\n' "$(text dry_run_done)"
    return 0
  fi
  if ! confirm; then
    printf '\n  %s\n\n' "$(text cancelled)"
    return 0
  fi

  check_binary_path
  if portal_installed; then revert_integration --uninstall-portal; fi
  if udiskie_installed; then revert_integration --uninstall-udiskie-unlock; fi
  if [[ ! -x $BIN_PATH ]] && { portal_installed || udiskie_installed; }; then
    note "$(text binary_missing)"
  fi
  # xdg-mime stops reporting a handler once its program or desktop entry is gone.
  restore_folder_handler
  check_binary_path
  if [[ -e $BIN_PATH ]]; then
    rm -f -- "$BIN_PATH"
    info "$BIN_PATH"
  fi
  remove_files
  remove_shortcuts
  if [[ $PURGE == yes ]]; then
    purge_user_data
  else
    note "$(text kept_settings)"
  fi
  for backup in "$CONFIG_HOME"/hypr/bindings.*.bak.* "$HOME/.config"/hypr/bindings.*.bak.*; do
    if [[ -e $backup ]]; then
      note "$(text backups_kept)"
      break
    fi
  done
  info "$(text removed)"
}

if [[ ${STRATA_UNINSTALLER_TESTING:-0} != 1 ]]; then
  main "$@"
fi
