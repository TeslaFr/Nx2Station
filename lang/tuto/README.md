# Console tutorial texts

One JSON file per language for the setup assistant: the texts of its pages
and steps, and under `console` the labels of the console's own screens,
written exactly as the console shows them when it is set to that language.
The assistant paints those labels on its reproduced screens and names them
in the steps, so they must match the console word for word.

The assistant shows the file of the interface language: `en`, `fr`,
`es`, `de`, `it`, `pt`, and `zh-Hans` for Chinese; the other interface
languages read `en.json`. The interface has no language yet for `en-GB`,
`nl`, `ru`, `ja`, `ko` and `zh-Hant`: those files ship and are tested, but
nothing shows them.

`fr.json` is the reference: every file has all of its keys and no other,
and the tests check it. The texts use a small markup:

- `{c:key}`: a console label of the same file (`{c:save}`);
- `{v:key}`: an example value (`{v:dnsPrimary}`);
- `{btn:A}`: a controller button;
- `**text**`: bold.

## Adding a language

1. Copy `fr.json` to `<code>.json` and translate it, keeping every
   placeholder. Set the console to that language and copy each label from
   its screens.
2. Add the file to `FILES` in `src/app/tuto/texts.rs` and, when the
   interface has the language, map it in `Texts::of`.
3. Run `cargo test --features desktop`: the tests check the keys, the
   placeholders, that each `{c:key}` names a label of the same file, and
   the keyboard rows.

## What was read off a console

Read off a console set to the language, in every file: the HOME menu, the
System Settings menu, the network list, the whole manual setup form, its
drop-down lists and the buttons at the bottom of the screen.

Approximations, the closest translation, in every file: `saved` (the
"settings saved" message), `promptDnsPrimary`, `promptDnsSecondary`,
`promptIpAddress` (the number pad's prompts) and `show` (the password's
"show" box).

| File | Console language | Keyboard keys (`quit`, `enter`, `caps`, `space`, `enterKey`, `kbOk`) | Cable menu (`wiredConnect`, `wiredEdit`, `wiredReset`) |
|---|---|---|---|
| `fr.json` | Français | reference | read |
| `en.json` | English (US) | approximation | the English (UK) labels |
| `en-GB.json` | English (UK/Australia) | approximation | read |
| `de.json` | Deutsch | read | approximation |
| `es.json` | Español (España) | read | approximation |
| `it.json` | Italiano | approximation | read |
| `nl.json` | Nederlands | approximation | read |
| `pt.json` | Português (Portugal) | approximation | read |
| `ru.json` | Русский | approximation | read |
| `ja.json` | 日本語 | read | read |
| `ko.json` | 한국어 | approximation | read |
| `zh-Hans.json` | 简体中文 | approximation | read |
| `zh-Hant.json` | 繁體中文 | approximation | read |

French (Canada), Spanish (Latin America), Portuguese (Brazil) and the
other console languages have no file yet.

## Particularities of the console

- **Spanish:** the Ⓐ button reads "Confirmar" (`ok`), but "Aceptar" on the
  HOME Menu and in confirmation windows; the keyboard's OK key reads
  "Vale" (`kbOk`).
- **Russian:** no security and "not connected" both show as "—"
  (`securityNone`, `noConnection`). The form's title is "Настройка
  вручную" while the list entry is "Настроить вручную": `manualSetup` uses
  the list entry, the one to select. In the IPv4 drop-down the option reads
  "Автоматическое получение", but the row shows "Автоматически"
  (`automatic`).
- **Korean:** the "Parental Controls" menu stays in English.
- **Japanese, Korean, Chinese:** the security types have no hyphen
  ("WPA2 Personal"; `securityWpa`, `securityWpa2`, `securityWpa3`).
- **Simplified Chinese:** the Proxy section is "代理服务器".
- **Japanese and Chinese:** parentheses are full-width, as on the console:
  "IPアドレス（IPv4）".
- **Keyboard:** the console's on-screen keyboard follows its keyboard
  setting, not its language. `keyboardRows` holds the usual layout of each
  language: AZERTY in French, QWERTZ in German, QWERTY elsewhere.

## Conventions of the texts

- "Confirm with OK" is `{c:kbOk}`, so that Spanish shows "Vale"; "press
  OK" in the saved dialog is `{btn:A}`, which reads the same everywhere.
- The example router addresses in the texts follow the country: for
  instance 192.168.178.1 (Fritz!Box) in German and Dutch, 192.168.11.1 in
  Japanese, 192.168.31.1 in Simplified Chinese, 192.168.219.1 in Korean.
- Address: informal in German, Spanish, Italian, Dutch and Portuguese, as
  the console is; formal in Russian; polite forms in Japanese and Korean.
