# Logo: two notes

A sticky note stuck over another one, slightly crooked, with a lifted corner.
This folder replaces `assets/logo` as it is. `svg/symbol.svg` and `png/symbol-1024.png` no longer exist: the icon has no background tile any more, so the icon is the symbol.

## Files
| File | Use |
|---|---|
| svg/icon.svg, png/icon-32..1024.png | main icon |
| svg/icon-small.svg, png/icon-16.png, icon-20.png, icon-24.png | up to 24 px: straight notes, on the pixel grid |
| app.ico | Windows application (16, 20, 24, 32, 40, 48, 64, 128, 256) |
| favicon.ico | website |
| svg/logo.svg, png/logo-1600.png | icon and name, on a light background |
| svg/logo-dark.svg, png/logo-dark-1600.png | icon and name, on a dark background |
| svg/logo-black.svg, logo-white.svg | icon and name, single color |
| svg/symbol-black.svg, symbol-white.svg | icon, single color |
| png/apple-touch-icon.png (180), icon-192.png, maskable-512.png | iOS, Android, PWA |

## Colors
| Role | HEX |
|---|---|
| Front note | #FFC34F to #FF9F12, around the `Theme.brand` amber (#FFA81F) |
| Back note | #B79BFF to #7C5CE6, the hue of the violet paper of the app |
| Lifted corner | #FFF8D6 to #FFD05A |
| Name | #38260C (`Theme.on-brand`), #FFF6E0 on dark |
| Hyphen | #FFA81F |

Violet belongs to the logo: the accent of the interface stays amber.

## Rules
- Free margin around the logo: at least the width of the lifted corner (a quarter of the icon).
- Up to 24 px, use the small version.
- Do not stretch it, rotate it, change its colors or put the icon in another tile.
- The name is Inter Bold (OFL license), converted to outlines.
