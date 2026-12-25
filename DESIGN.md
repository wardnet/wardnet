---
version: alpha
name: Wardnet
colors:
  primary: "#12b981"
  on-primary: "#11152b"
  primary-soft: "#e7f8f0"
  on-primary-soft: "#0e9266"
  background: "#f4f3ee"
  surface: "#ffffff"
  surface-sunken: "#eceae2"
  line: "#e6e4dc"
  line-strong: "#d6d3c8"
  ink: "#11152b"
  ink-2: "#5b6178"
  ink-3: "#8a90a6"
  ink-4: "#abb1c4"
  sidebar: "#11152b"
  sidebar-line: "#2a3155"
  sidebar-ink: "#c9cce0"
  sidebar-ink-muted: "#7e859b"
  sidebar-active: "#1b2140"
  sidebar-ink-active: "#ffffff"
  warn: "#f1b13b"
  warn-soft: "#fcefcf"
  on-warn-soft: "#6b4a05"
  danger: "#e5484d"
  danger-soft: "#fde8e8"
  on-danger-soft: "#8a1a1f"
  info: "#4d8df6"
  info-soft: "#dde9fe"
  dark-background: "#0c1022"
  dark-surface: "#1b2140"
  dark-surface-sunken: "#080b16"
  dark-line: "#2a3155"
  dark-line-strong: "#38406a"
  dark-ink: "#ecedf2"
  dark-ink-2: "#c2c6d4"
  dark-ink-3: "#8a90a6"
  dark-ink-4: "#5b6178"
  dark-primary-soft: "#103d2a"
  dark-on-primary-soft: "#57e0a3"
  dark-sidebar: "#080b16"
  dark-sidebar-line: "#1c2444"
  dark-sidebar-ink: "#b6bbcf"
  dark-warn-soft: "#3a2d10"
  dark-on-warn-soft: "#f1b13b"
  dark-danger-soft: "#3a1518"
  dark-on-danger-soft: "#ff8a8e"
  dark-info-soft: "#122749"
typography:
  h1:
    fontFamily: Inter Tight
    fontSize: 22px
    fontWeight: 600
    lineHeight: 1.2
    letterSpacing: -0.02em
  h2:
    fontFamily: Inter Tight
    fontSize: 18px
    fontWeight: 600
    lineHeight: 1.3
    letterSpacing: -0.01em
  h3:
    fontFamily: Inter Tight
    fontSize: 16px
    fontWeight: 600
    lineHeight: 1.4
  body:
    fontFamily: Inter Tight
    fontSize: 13px
    fontWeight: 400
    lineHeight: 1.5
  body-strong:
    fontFamily: Inter Tight
    fontSize: 13px
    fontWeight: 600
    lineHeight: 1.5
  label:
    fontFamily: Inter Tight
    fontSize: 12px
    fontWeight: 500
    lineHeight: 1.35
    letterSpacing: 0.06em
  caption:
    fontFamily: Inter Tight
    fontSize: 12px
    fontWeight: 400
    lineHeight: 1.35
  micro:
    fontFamily: Inter Tight
    fontSize: 11px
    fontWeight: 500
    lineHeight: 1.3
  metric:
    fontFamily: Inter Tight
    fontSize: 32px
    fontWeight: 600
    lineHeight: 1.05
    letterSpacing: -0.03em
  metric-unit:
    fontFamily: Inter Tight
    fontSize: 18px
    fontWeight: 500
    lineHeight: 1.3
  mono:
    fontFamily: JetBrains Mono
    fontSize: 13px
    fontWeight: 400
    lineHeight: 1.5
spacing:
  xs: 6px
  sm: 8px
  md: 12px
  pad: 18px
  row: 52px
rounded:
  sm: 6px
  control: 8px
  md: 10px
  lg: 14px
  xl: 20px
  full: 999px
components:
  button:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.ink}"
    rounded: "{rounded.control}"
    height: 34px
  button-primary:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.on-primary}"
    rounded: "{rounded.control}"
    height: 34px
  card:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.ink}"
    rounded: "{rounded.lg}"
    padding: "{spacing.pad}"
  modal:
    backgroundColor: "{colors.surface}"
    rounded: "{rounded.lg}"
  drawer-bottom:
    backgroundColor: "{colors.surface}"
    rounded: "{rounded.xl}"
  pill-warn:
    backgroundColor: "{colors.warn-soft}"
    textColor: "{colors.on-warn-soft}"
    rounded: "{rounded.full}"
  pill-down:
    backgroundColor: "{colors.danger-soft}"
    textColor: "{colors.on-danger-soft}"
    rounded: "{rounded.full}"
  sidebar:
    backgroundColor: "{colors.sidebar}"
    textColor: "{colors.sidebar-ink}"
---

# Wardnet design system

How Wardnet's interfaces look and sound. The front matter above holds the values. They come from
`@wardnet/styles`, published by the
[wardnet-design-system](https://github.com/wardnet/wardnet-design-system) repository with the components
in `@wardnet/ui`; a value changes there first. Why the type scale is as it is:
[ADR-0012](docs/adr/0012-typography-scale-and-roles.md).

This document decides how the interface looks. Behaviour patterns and wording are in
[docs/WEBUI-DESIGN-GUIDELINES.md](docs/WEBUI-DESIGN-GUIDELINES.md); where the two disagree on colour, type,
casing, shadows or sizes, this one wins.

## Overview

Wardnet is a self-hosted privacy gateway, and its interface is calm, dense and technical. Three things
carry the look:

- **Paper**: warm off-white surfaces, not stark white.
- **Ink**: a deep, near-black navy for text and the sidebar.
- **Emerald**: the single accent, used sparingly.

Hairlines rather than heavy borders, soft shadows rather than hard ones, one accent and never a rainbow.

## Colors

Code uses the CSS token, never a raw hex value. Tokens switch between light and dark through
`[data-theme="dark"]`. A `dark-` color in the front matter is the dark value of the color it is named
after; a color without one is the same in both.

| Colors | CSS tokens | Use |
|---|---|---|
| `background`, `surface`, `surface-sunken` | `--bg`, `--bg-card` and `--bg-elev`, `--bg-sunken` | page; cards and raised surfaces; footers and wells |
| `line`, `line-strong` | `--line`, `--line-strong` | hairlines; stronger dividers |
| `ink`, `ink-2`, `ink-3`, `ink-4` | the same names | primary text; secondary; labels and captions; disabled |
| `primary`, `on-primary` | `--accent`, `--accent-ink` | primary action and active state; text on it |
| `primary-soft`, `on-primary-soft` | `--accent-soft`, `--accent-soft-ink` | tinted surface; text on it |
| `warn`, `danger`, `info`, with their `-soft` pairs | the same names, `--warn-soft-ink` for text | status only |
| `sidebar` and its variants | `--side-*` | the sidebar, dark in both themes |

Charts cycle accent, info, warn, ink-3 (`--chart-1` to `--chart-4`). A chart with two series uses the
first two. Extend the cycle rather than inventing a palette.

## Typography

**Inter Tight** for the interface and headings, **JetBrains Mono** for addresses, identifiers and code.

One scale serves every app: 11, 12, 13, 14, 16, 18, 22, 26 and 32 px. Default text is 13 px. Sizes do not
change with the screen.

Text is set by naming a voice, `<Text variant="label">` or `<Heading level={1}>` from `@wardnet/ui`:

| Voice | Use |
|---|---|
| `h1`, `h2`, `h3` | page title; section; modal or card block |
| `body`, `body-strong` | default text; emphasis within it |
| `label` | card titles, stat labels and table headers, in uppercase |
| `caption`, `micro` | help text; the smallest details |
| `metric`, `metric-unit` | a headline number; the unit beside it |
| `mono` | MAC and IP addresses, endpoints |

The `size` and `weight` props cover a one-off. A color class may override a voice's color.
`typography-conventions.test.ts` in each app rejects raw `text-*` size and `font-*` weight classes.

## Layout

A dark sidebar stays constant beside a Paper content area. A page has a top bar with its `h1`, then a grid
of stat tiles, then cards holding tables or charts. Card and section padding is `--pad`; a table or list
row is `--row-h`.

## Elevation & Depth

| Token | Use |
|---|---|
| `--shadow-card` | a card at rest |
| `--shadow-pop` | anything floating: popover, menu, modal |

Both are soft and low in contrast, and deeper in the dark theme. Structure comes from `--line` hairlines,
not boxes.

## Shapes

`sm` for small chips, `control` for buttons and selects, `md` for inner blocks, `lg` for cards, stat tiles
and modals, `xl` for the top of a bottom drawer, `full` for pills and toggles.

## Motion & Micro-interaction

| Token | Duration | Use |
|---|---|---|
| `--duration-snap` | 120ms | hover and press |
| `--duration-slide` | 200ms | open and close |
| `--duration-stream` | 600ms | data arriving |

Easing is `--ease-default`, `cubic-bezier(.2,.8,.2,1)`.

## Voice & Content Strategy

Precise, compact and trustworthy.

## Components

`@wardnet/ui` holds the primitives, which know nothing about Wardnet's domain. Compositions the apps share
are in `source/web`.

- **Button**: primary is Emerald with Ink text. Ghost has no fill. Danger is red text, and fills on hover.
- **Card**: a hairline border and `--shadow-card`.
- **StatTile**: a `label`, a `metric` and its `metric-unit`, with an optional sparkline.
- **Pill**: a status in one of five tones: ok, warn, down, info or ghost.
- **Table**: `label` headers, 13 px rows, `mono` for addresses, hairlines between rows and no stripes.

## Do's and Don'ts

- Do keep Emerald to one primary action per view, the active state and the first chart series.
- Do use a status color only for a status.
- Do use a voice before setting a size or weight.
- Don't write a raw hex value where a token exists.
- Don't separate content with boxes where a hairline will do.
