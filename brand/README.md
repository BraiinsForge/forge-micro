# Brands

The boards of the pair carry two brands. One directory here holds one
brand, and both directories live in this tree, because both trees build
boards that ship them.

| Brand | Boards |
|-------|--------|
| Forge Firmware | `rp2040`, `hashnode`, `forge-axe` |
| uBOS | every other board in either tree |

The brand is a board fact, so each board declares it in its own
`.cargo/config.toml`, beside that board's chip and log level:

```toml
[env]
UBOS_BRAND = { value = "../../brand/forge", relative = true }
```

`relative = true` resolves the value against the directory that holds
the `.cargo` directory, which is the crate directory, and not against
`.cargo/` itself. A board in the internal repository needs one more step
up, because this tree is a submodule of that one.

A nix build reads none of those files. Crane runs cargo from the flake
root, so a crate's own `.cargo/config.toml` is never an ancestor of the
directory cargo starts in. Each nix build therefore passes `UBOS_BRAND`
in the environment, from the board table in `nix/brands.nix`. The
declaration does not say `force = true`, so the environment wins, which
is what lets nix state the brand per board.

Two statements of one fact cannot import each other, so a check gates
their agreement. `brand-declaration`, from `nix/brand-gates.nix`, fails
when a board's `.cargo/config.toml` and `nix/brands.nix` name different
directories. This tree's call also fails when a brand directory is
incomplete; the internal repository reaches the same directories
through this submodule and leaves that half to the call here.

## brand.json

| Key | Use |
|-----|-----|
| `name` | the page title, and the `alt` text of the wordmark |
| `icon` | the file name of the tab icon in this directory, `favicon.png` or `favicon.svg` |

Every key is required. `ubos/ubos-webui/build.rs` reads the file and
fails the build when a key is absent.

## brand.css

`brand.css` holds the colours of the pages. It is the licence block and
one `:root` rule, with one custom property on each line:

| Property | Use |
|----------|-----|
| `--accent` | the brand colour |
| `--accent-hi` | the hover colour |
| `--accent-text` | the text colour on an accent background |
| `--warn` | the colour of the warning badge on the events page |

`ubos/ubos-webui/build.rs` puts the rule into the `<style>` block in
the head of each page, and it leaves out the licence block. So a new
colour is a line in each `brand.css`, a `var()` in the stylesheet that
uses it, and an entry in the list of properties the pages read, in
`nix/brand-gates.nix`. No other file changes.

`brand-declaration` holds each file to that form, because the rule goes
into the page with nothing to escape it. Each value is a six-digit hex
value, and every brand defines the same properties. A brand that lacks
one would lose that colour with no failure.

## The five files beside them

| File | Use |
|------|-----|
| `dashboard-logo.svg` | the wordmark of the dashboard, gzipped and served at `/dashboard-logo.svg` |
| `login-logo.svg` | the wordmark of the login page, gzipped and served at `/login-logo.svg` |
| the file that `icon` names | the tab icon, encoded into each page as a `data:` URI |
| `screen-logo.svg` | the logo that a board shows on its screen at boot |
| `screen-logo.sha256` | the hash of each rendering of `screen-logo.svg` |

`ubos/ubos-webui/build.rs` reads the first three. A wordmark is the
published asset, taken from the brand's page on the design site and not
redrawn.

The icon is a `.png` or an `.svg` file. `build.rs` gets the type of the
`data:` URI from the extension, and it stops the build on any other
extension. The two brands use different types:

| Brand | Icon | Source |
|-------|------|--------|
| Forge Firmware | `favicon.svg` | the published white symbol on a black square |
| uBOS | `favicon.png` | the tab icon of the logo page, scaled down to 32x32 |

The Forge icon is the published white symbol on a black square. The
design site publishes the symbol in black and in white, and each one
has no background, so one colour is lost on a light tab bar or on a dark
tab bar. The square is not published. It lets the icon show on the two
tab bars, and the symbol itself is not redrawn. To make the icon follow
the colour scheme instead, remove the square and add a
`prefers-color-scheme` rule that sets the fill of the symbol. Safari
does not show an SVG tab icon, so Safari shows no Forge icon. Safari can
then ask the board for `/favicon.ico`, which is the third request that
the next paragraph describes. The Forge brand accepts this cost.

Keep the icon inside the page. A board answers as few as two requests at
once, so a page that loads its icon from a path needs a third request
and loses its wordmark instead. A page that offers no icon at all is no
better: the browser then asks for `/favicon.ico` by itself.

Keep the icon small. Every byte of it is in both pages, both pages
are in flash, and `ubos/ubos-webui/src/tests/dashboard.rs` holds a size
budget over each one. Keep a PNG icon at 32x32. The design site
publishes each icon at 192x192 and at 512x512, and either one at full
size puts both pages over budget. Remove the IDs and the size
attributes from an SVG icon, and do not change its paths.

## The logo of the screens

`screen-logo.svg` is the logo of the brand for a dark background, also
taken from the design site and not redrawn. It is the only source for
every screen. `ubos/ubos-screen/build.rs` renders it for each screen at
build time, and the firmware embeds the result:

| Screen | Size | Rendering |
|--------|------|-----------|
| SH1106 OLED | 128x64 | one bit a pixel, lit where the logo covers half of the pixel or more |
| LCD of the front panel | 480x320 | 16 levels of coverage a pixel, which the screen shows in white |

The build script scales the logo by one factor, so the logo keeps its
shape. The logo gets the largest size that fits the screen inside a
margin, and it stands in the middle of the screen. A rendering holds the
shape of the logo and no color, so use a logo of one color. Use a logo
whose strokes stay wider than one pixel at 128x64. A long wordmark on
one line does not: use the stacked form of the logo.

The rasterizer decides each pixel, so a new version of it can change a
rendering with no edit here. `screen-logo.sha256` holds one line for
each screen, the hash of the rendering and the name of the screen. The
build stops when a rendering has a different hash. The message then
gives the paths of the two images and the two lines to record. Look at
the images first. Do the same after a change to `screen-logo.svg`, and
for a new brand, which starts with an empty `screen-logo.sha256`.

## Four rules a new brand must obey

**The wordmark uses one near-white fill.** The light theme flips the
wordmark to near-black with a CSS `invert()` filter. A single orange
fill obeys "one colour" and inverts to cyan, so the fill must be white
or a grey close to white. A wordmark of more than one colour needs a
different plan for the light theme.

**The wordmark is drawn 24px high or higher.** The design site gives
the smallest height of each logo on a screen: 24px for the Forge logos
and 20px for the Braiins logo. One rule serves both brands, so it takes
the larger height, and `.logo img` in `common.css` sets it.

**The wordmark is no wider than 290px at that height.** The height is
fixed and the width follows the file's aspect, so a wide lockup is what
pushes the nav links off the bar and out of the login card. The uBOS
wordmarks render 153px wide. The Forge dashboard wordmark renders 256px
wide and the Forge login wordmark 286px wide. The login card leaves
296px inside its padding, so the cap stops short of it. `.logo img`
caps the width and scales a wider file down inside the cap rather than
moving the page, so a wordmark past the cap is shown too small, not
rejected.

**`--accent-text` must reach 4.5:1 against `--accent` and against
`--accent-hi`.** Three rules put text on an accent background, and two
of them lighten that background to `--accent-hi` on hover while the text
colour stays. So the text colour meets two backgrounds, not one, and
both pairs must clear WCAG AA for normal text. White on the Forge
orange `#fe4e27` gives 3.32:1 and fails, which is why that brand puts
near-black text there instead. Measure both pairs before you choose
them: no gate measures them for you. `brand-declaration` checks that
each colour is a six-digit hex value and nothing more, because the
shipped uBOS brand fails this rule and a gate would refuse a palette
the design team has approved. The rule is a target until that is
resolved.

uBOS does not meet this rule on hover today. White on Violet 50
`#8b7cff` gives 3.27:1. The resting pair passes at 4.98:1, and the
failure is older than this file: the rules carried a literal `#fff`
before `--accent-text` existed, so the brand knob inherited the gap rather
than opening it. Fixing it means either a darker Violet 50 or a hover
text colour of its own, and both are design-team decisions. See the
section on uBOS and white text below.

## One file carries the whole wordmark

A page shows its own wordmark and nothing else beside it. A brand that
needs more words in its wordmark puts them in that file, because there
is no second element to put them in. The two pages can show different
files, and a brand that needs one mark on both pages ships two copies.

`name` is not the contents of a wordmark file, and the two are allowed to differ.
`name` is the product, which the page title and the wordmark `alt` text
carry. The wordmarks are the marks the design site publishes for that
product. uBOS is the case where they differ on purpose: the mark is the
Braiins wordmark, and the title says uBOS. Do not "correct" one to
match the other.

## Where each asset comes from

| Brand | Page |
|-------|------|
| Forge Firmware, dashboard | `design.braiins.com/braiins-forge/logos/forge-firmware-logo` |
| Forge Firmware, login page | `design.braiins.com/braiins-forge/logos/braiins-forge-logo-horizontal` |
| Forge Firmware, tab icon | `design.braiins.com/braiins-forge/logos/braiins-forge-symbol` |
| uBOS, both pages | `design.braiins.com/braiins/logos/braiins-logo` |

Each page publishes the lockup for a light background and the lockup for
a dark background. Take the dark-background one: it is white, which is
what the `invert()` rule needs. The uBOS tab icon is the icon that page
shows in the browser tab.

The design site also holds the colours. The uBOS accent is Violet 60
and its hover colour is Violet 50, at
`design.braiins.com/braiins/colors`. The Forge accent is Forge Orange
50, its hover colour is Forge Orange 40, and its text colour is Forge
Gray 100, at `design.braiins.com/braiins-forge/colors`. Take the Forge
colours from that page and not from the Braiins palette, which has an
Orange 50 of its own.

The uBOS warning colour is Orange 40 of the Braiins palette. The Forge
warning colour is the Warning status colour of
`design.braiins.com/braiins-forge/design-system/color-usage`. Forge has
no status palette of its own, and that page takes its status colours
from IBM Carbon.

The design site also names Braiins Sans as the font of both brands. The
pages do not use it, and a brand directory holds no font. The comment on
the `font` of `body` in `common.css` gives the reason.

## uBOS keeps white text on its accent

The Braiins palette shows Violet 60 `#6b50ff` with black text. Black on
that violet gives 4.22:1, which fails the 4.5:1 rule above. White gives
4.98:1, so `--accent-text` is white. Ask the design team before you change
it.

White on Violet 50 `#8b7cff`, the hover background, gives only 3.27:1.
Black is the mirror of that and not an escape: it gives 6.42:1 on
Violet 50 and 4.22:1 on Violet 60. The two violets are far enough apart
that light text clears one and dark text clears the other, so no single
`--accent-text` clears both. This brand therefore needs a changed Violet
50 or a fourth colour for text on hover, and that choice belongs to the
design team rather than to this file.

## Each brand has its own warning colour

A warning and a primary button must not read as the same colour. The
uBOS accent is violet and its warning is orange, so the two are far
apart. The Forge accent is orange, so an orange warning reads as the
accent: Braiins Orange 40 and Forge Orange 50 measure 1.35:1, and a
pair that close is one colour to a reader. The Forge design system
gives its warnings yellow `#f1c21b`, which keeps them apart from the
accent, so the warning colour is a brand value and not a shared one.

The warning badge has dark text, because white fails 4.5:1 on both
warning colours.
