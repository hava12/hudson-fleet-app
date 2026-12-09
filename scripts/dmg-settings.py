# dmgbuild 설정: 받은 dmg 를 열면 앱과 "응용 프로그램" 폴더가 화살표와 함께 뜬다 (끌어다 놓아 설치).
# Finder 를 자동 제어하지 않고 창 모양(.DS_Store)을 직접 만든다.
#   dmgbuild -s scripts/dmg-settings.py -D app=<hudson-fleet.app 경로> "hudson-fleet" hudson-fleet-<버전>-mac-arm64.dmg
#   (네이티브 앱도 같은 설정으로: hudson-fleet-native-<버전>-mac-arm64.dmg)
import os.path

app = defines.get("app", "target/release/bundle/macos/hudson-fleet.app")  # noqa: F821 (dmgbuild 가 넣어 줌)
name = os.path.basename(app)

format = "ULFO"  # lzfse (macOS 10.11+), zip 보다 작다
files = [app]
symlinks = {"Applications": "/Applications"}
# 볼륨 아이콘: Tauri 앱은 icon.icns, 네이티브 앱(mac/)은 AppIcon.icns
icon = next((p for p in (os.path.join(app, "Contents", "Resources", n) for n in ("icon.icns", "AppIcon.icns")) if os.path.exists(p)), None)

# 창: 앱(왼쪽) → 응용 프로그램(오른쪽), 사이에 화살표
# 바탕: scripts/dmg-background.swift 로 그린 그림 (@2x 가 옆에 있으면 Retina 용으로 함께 들어감)
background = defines.get("bg", "scripts/dmg/background.png")  # noqa: F821
window_rect = ((200, 160), (560, 340))
default_view = "icon-view"
icon_size = 112
text_size = 13
icon_locations = {name: (140, 160), "Applications": (420, 160)}
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
