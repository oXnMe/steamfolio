#!/usr/bin/env bash
set -euo pipefail

APP_NAME="SteamFolio"
APP_DIR="dist/${APP_NAME}.app"
DMG_PATH="${1:-dist/SteamFolio-macOS-arm64.dmg}"
DMG_STAGING="dist/.dmg_staging"

if [[ ! -d "${APP_DIR}" ]]; then
  echo "Missing ${APP_DIR}. Run scripts/bundle_macos.sh first." >&2
  exit 1
fi

rm -rf "${DMG_STAGING}" "${DMG_PATH}"
mkdir -p "${DMG_STAGING}"
cp -R "${APP_DIR}" "${DMG_STAGING}/"
ln -s /Applications "${DMG_STAGING}/Applications"

hdiutil create \
  -volname "${APP_NAME}" \
  -srcfolder "${DMG_STAGING}" \
  -ov \
  -format UDZO \
  -imagekey zlib-level=9 \
  "${DMG_PATH}"

rm -rf "${DMG_STAGING}"
echo "Built macOS DMG image: ${DMG_PATH}"
