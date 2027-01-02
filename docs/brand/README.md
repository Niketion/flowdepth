# FlowDepth brand

**FlowDepth** is the product name. **See beyond the surface.** is the tagline. **FlowDepth Obsidian** is the theme and **Neri** is the mascot.

| Asset | Location and use |
| --- | --- |
| App mark and icons | [Runtime assets](../../assets/brand), [Windows icon](../../assets/icon.ico) and [brand registry](../../src/style/brand.rs) |
| Wordmarks | [Dark backgrounds](wordmark-dark-bg.svg) and [light backgrounds](wordmark-light-bg.svg). Use these for the README and public docs. |
| Social image | [SVG source](social-banner.svg) and [PNG export](social-banner.png) |
| Application captures | [Screenshots](screenshots) recorded for the brand milestone. Use a fresh capture when presenting a changed workflow. |
| Neri | [Canonical SVG set](../../assets/brand/neri), selected by [`NeriState`](../../src/widget/mascot.rs) and adjusted for light or dark surfaces. |

## Motion

[Appearance settings](../../src/screen/settings_page/appearance.rs) manage the [persisted motion preference](../../data/src/config/motion.rs). [`effective_preference`](../../src/style/motion.rs) uses an explicit choice when available and consults system reduced motion otherwise. Standard allows decorative and mascot animation. Reduced keeps essential feedback. Disabled removes visual motion while live data continues to update.

Use the [brand registry](../../src/style/brand.rs), [theme tokens](../../src/style/tokens.rs) and existing motion primitives. Keep the end state and layout legible at every configured motion level. The [M15 report](../archive/reengineering/M15-BRAND.md) records historical design and qualification.

## Usage and notices

The source code is [GPL-3.0-or-later](../../LICENSE). Inter and Azeret Mono use SIL Open Font License 1.1. The [font notice file](../../assets/fonts/LICENSE.txt) includes the font and icon font notices.

The FlowDepth name, logo, wordmark, app icon, social banner, Neri and screenshots are project identity assets. The source license does not grant trademark rights. Forks and redistributions should identify modifications and avoid implying endorsement. Formal trademark clearance, registration and legal review have not been completed. The code, executable and data path retain their compatibility names.
