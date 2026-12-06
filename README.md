# NX2 Station

**English** | [Français](README-FR.md)

Native Rust application for Windows, Linux, and macOS that runs local DNS and HTTP responders for Nintendo connection checks. It provides shared service controls, a per-device request overview with searchable traffic details, an optional DNS allowlist that relays chosen names through the host machine's resolver, and a notification area icon.

The application emulates local connection checks. It does not configure IP addresses, DHCP, routing, connection sharing, or firewall rules. A successful local connection test does not prove access to Nintendo services or guarantee that update prompts will disappear. Switch and Switch 2 behavior must be checked on your own hardware.

## Getting started

The project version is **0.2.0**. Download an archive from GitHub Releases and extract it before launching. Targets are Windows x64, Linux x64 (Ubuntu 22.04), Linux ARM64/aarch64 (Ubuntu 24.04), macOS Intel x86_64, and Apple Silicon aarch64 (macOS 11 minimum). Archives include both READMEs and notices; `SHA256SUMS` provides their checksums. Locally packaged archives are placed in `dist/`, which is ignored by Git.

- **Windows:** the release executable requests administrator rights through UAC to use ports 53 and 80. Allow incoming traffic on the console's local network when prompted by the firewall. The MSVC C/C++ runtime is statically linked. Graphics use Direct3D 12 through wgpu, preferring the WARP software adapter when supported and falling back to hardware.
- **Linux:** GTK 3, AppIndicator/StatusNotifier support, `gdbus`, Polkit (`pkexec`), and `setcap` are required. On first launch, Polkit authorizes only `setcap`; the GUI remains in your user session. A graphical Polkit agent must be running. The executable's filesystem must support Linux capabilities and must not be mounted with `nosuid`. Rebuilding, copying, or extracting the executable can require authorization again. Linux uses OpenGL.

- **macOS:** rendering uses Metal through wgpu, and the menu bar icon is created on the main thread. The `.app` bundle is ad hoc signed, without Apple notarization; approval in **System Settings → Privacy & Security** may be required. Normally keep **Listen on** (advanced options) at `0.0.0.0`: the current Apple kernel permits reserved-port listening on this wildcard address, while a specific IP address may require privileges. Automatic macOS elevation is not provided.

The interface speaks twelve languages: English, French, Spanish, German, Italian, Portuguese, Indonesian, Mandarin Chinese, Hindi, Bengali, Arabic and Urdu. It starts in the system's language when it is one of them, and in English otherwise, using the Windows UI language, Linux locale, or macOS user preferences through CoreFoundation. The language dropdown in the title bar shows the current language, with each entry written in its own tongue and a **System language** entry that returns to the desktop's language. Each language is one file in `lang/` (`lang/en.json`, `lang/fr.json`, `lang/es.json`, …): the code names a text by its English wording and every file, English included, says how it reads; a text a file lacks shows in English. The files are embedded in the executable at build time, so changing a translation means rebuilding. Scripts that Inter does not cover (Chinese, Devanagari, Bengali, Arabic) use the system's fonts. Arabic and Urdu are shaped and shown in reading order, Latin words and numbers included; the cards and the dialogs are mirrored (titles and labels on the right, actions on the left), while the title bar, the tables' column order and the traffic windows keep their left-to-right arrangement. It switches the interface and tray menu immediately without restarting DNS/HTTP, and your choice is saved. The same dropdown lives in the **Settings** window, opened with the gear button.

The theme follows the desktop by default (**System**); **Light** and **Dark** are available in **Settings**, along with the text size (the Ctrl +/- shortcuts still work and are remembered). Screen readers are supported through accesskit.

## First launch

The setup assistant opens the first time the application starts. Step 1 asks which connection links this PC to the console; the address of that connection is the one the console will use as its DNS. The assistant then shows the console's network setup step by step, with the screens reproduced, for a console connected by Wi-Fi or by cable (Ethernet; the settings are made before the cable is plugged in), in three address modes: automatic IP address, fixed IP with Internet, and fixed IP without Internet. You can skip it at any time with **Skip the tutorial**. To open it again, use **Setup assistant** in the empty devices list or in **Settings**. It is available in French, English, Spanish, German, Italian, Portuguese and Chinese; the other interface languages see it in English.

## Configure the application and Nintendo Switch

### 1. Prepare the network

Connect the PC and console to the **same local network**. Avoid a guest network that isolates devices. Find the PC's local **IPv4 address** on that interface and the network's **subnet mask**; for example, `192.168.1.27` and `255.255.255.0`.

All addresses below are examples to adapt. A manually assigned console address must be unused and reserved for this purpose, or otherwise excluded from the router's DHCP assignments.

### 2. Configure the application

Launch NX2 Station and accept the authorization request if shown.

| Field | Value |
| --- | --- |
| **This PC's IP** | The PC's actual local IPv4 address, such as `192.168.1.27`. Do not use `0.0.0.0` here. The **Detected** dropdown lists the addresses found on this PC; a typed address that belongs to no interface gets a warning. |
| **Listen on** (advanced options) | `0.0.0.0` listens on all IPv4 interfaces. To avoid conflicts or select one interface, use the PC's local address, such as `192.168.1.27`. |
| **DNS for allowed domains** (advanced options) | The resolver used for the names your rules allow; empty means automatic. See [Controlled DNS forwarding](#controlled-dns-forwarding). |

The DNS and HTTP ports are fixed at **53 and 80** and always shown beside the service state. A field saves itself when it loses focus or on Enter, with a brief confirmation; an invalid address is refused and explained under its own field.

Click **Start DNS + HTTP** and check that both services are active. The PC firewall must allow the console to reach **UDP 53 and TCP 53/80**. Starting the services saves the settings; services remain stopped on the next application launch.

### 3. Configure the console

Open **System Settings → Internet → Internet Settings**, then create a connection using **Manual Setup**. Labels can vary by console and system version.

| Wi-Fi setting | Value |
| --- | --- |
| **Connection name** | `DnsProtect`, or any name you prefer. |
| **SSID** | Your exact Wi-Fi network name. |
| **Security** | Your network's security type, usually **WPA2-PSK (AES)**. |
| **Password** | Your Wi-Fi password. |

Set **IP Address Settings** to **Manual**. This example assumes a `192.168.1.x` network with the PC at `192.168.1.27`.

| IP setting | Value |
| --- | --- |
| **IP address** | A free address in the same subnet, such as `192.168.1.200`, if available and reserved for this use. |
| **Subnet mask** | Your network's actual mask, for example `255.255.255.0`. |
| **Gateway** | To prevent normal IPv4 routing to the Internet, an **unused address in the same subnet**, such as `192.168.1.254` only if no device uses it. |

`192.168.253.254` is suitable only for a matching subnet, such as `192.168.253.x` with mask `255.255.255.0`; it is not a universal gateway value. Devices in the same subnet can communicate locally without a working gateway; see [RFC 1122, section 3.3.1](https://www.rfc-editor.org/rfc/rfc1122.html#section-3.3.1).

Set **DNS Settings** to **Manual**:

| DNS setting | Value |
| --- | --- |
| **Primary DNS** | The PC's local IPv4 address, for example `192.168.1.27`. |
| **Secondary DNS** | `000.000.000.000`. |

Do not add a public secondary DNS server: it would offer another resolution path. Save the connection and run its connection test. Check that the console's DNS and HTTP requests are counted on its row in the application's **Devices** table.

Nintendo's official instructions cover [manual Wi-Fi setup](https://www.nintendo.com/fr-fr/Assistance/Depannage/Comment-configurer-une-connexion-Internet-sans-fil-manuellement-sur-Nintendo-Switch-1494762.html) and [manual DNS settings](https://www.nintendo.com/fr-fr/Assistance/Depannage/Comment-saisir-les-parametres-du-DNS-manuellement-sur-la-Nintendo-Switch-2-ou-la-Nintendo-Switch-1496747.html). Use the values described above for this setup.

### 4. Understand the isolation limits

The PC acts as a local DNS responder that redirects the supported Nintendo test domains to itself, then answers their HTTP requests. Other domains are refused, except names allowed by a DNS rule, which are relayed through the host machine's own resolver (see [Controlled DNS forwarding](#controlled-dns-forwarding)), and names on the built-in ban list, which receive the sinkhole answer (see [Banned domains](#banned-domains)).

**DNS alone is not a firewall and does not guarantee Internet isolation.** It does not block connections to known IP addresses or other network paths. An unused gateway prevents normal IPv4 routing but does not guarantee isolation for every protocol.

For an offline network, use a dedicated network with no Internet access, or block the console's Internet access at the router for **both IPv4 and IPv6**. Do not share the PC's Internet connection with this network.

### 5. Can IP settings remain automatic?

Yes: **Automatic / DHCP** can assign the console's address while DNS remains manually set to the PC. However, DHCP usually also supplies the router's **real gateway**. If that gateway has Internet access, DNS filtering cannot guarantee isolation. For the offline setup above, keep the manual IP settings or enforce isolation on the network itself.

## Window, devices, and settings

The **gear button** opens the **Settings** window: language, theme (**System**, **Light**, **Dark**), text size (the Ctrl +/- shortcuts are adopted and remembered), the runtime download checkbox described in [Scripts](#scripts), and an About section. Everything applies at once and is saved.

**Stop** stops both services. **Devices** lists one row per device that contacted the application, identified by its IP address, with four counters:

- **DNS refusals:** queries for domains outside the local answers, the ban list and the rules, answered `REFUSED`.
- **DNS successes:** queries answered with the advertised IP, plus allowed names relayed upstream (result `Forwarded`).
- **HTTP:** requests that received a response, whatever its status.
- **Others:** everything else, such as banned answers (result `Banned`), `NODATA` answers, invalid packets, errors, timeouts, and refused connections.

Errors that no device caused are counted on a **server** row. At most 256 devices are listed; later ones share an **other devices** row. Counters are not capped. **Reset counters**, in the card's **...** menu, erases the counters and the history after a confirmation; both disappear when the application quits.

Each row shows the device's **name** with its address underneath, and an **origin** badge, **Detected** or **Added**. To list a device that never contacts the application, for example because DNS and HTTP are disabled on it, select **+ Add** above the table and fill the labelled fields of the dialog. In the row's **...** menu, or with a right click anywhere on the row, **Name** sets or changes the name of any device (an empty name removes it), **Copy IP** and **Copy MAC** copy the addresses, and **Remove** forgets an added device, name included. A name is attached to the IP address. Added devices and names are stored in `settings.json` and survive **Reset counters** and restarts; added devices do not count toward the 256-device limit. A detected device that was only named is listed again, with its name, the next time it contacts the application.

Hover a device's row to see its **MAC address**. It is read from the operating system's neighbor (ARP) table (`/proc/net/arp` on Linux, the system `arp` command on Windows and macOS); the application sends nothing on the network to obtain it. The address is therefore only known for a device on the same local network that this computer has exchanged traffic with recently; otherwise the tooltip says the MAC address is unknown.

The visible **Traffic** button of a row opens that device's requests in a separate window: local timestamps (the UTC stamp is one hover away), client address and port, service, domain/path, request type, and result. The result is coloured - refused in orange, banned and errors in red, successes in green - always with its text. **All / Refused / Success / HTTP** buttons filter at a glance, **Filter** searches every field, Ctrl+F lands in it and Escape empties it; a right click on a domain copies it or allows it straight from a refused row. Only the last **5,000 entries**, all devices combined, are retained in memory, so a busy device can push out the lines of a quiet one while its counters stay intact. Several traffic windows can be open at once.

The main window has no system title bar; a thin border outlines it, and each traffic window, so overlapping windows can be told apart. The painted **–  □  ✕** buttons at the top right minimize, maximize, and hide to the notification area respectively; ✕ keeps the services running, exactly like the window's own close (the application says so once, the first time). A double click on the free space of the title bar maximizes, dragging it moves the window, and thin zones along every edge resize it. **Quit** stops the services and exits. In a traffic window, the same buttons appear and its ✕ really closes the window.

The notification area menu follows the service state: a disabled status line heads it (**services running** or **stopped**), the toggle entry names what a click will do (**Start DNS + HTTP** or **Stop DNS + HTTP**), and the icon is green while the services run, gray when they do not. **Open NX2 Station** brings the window back; **Quit NX2 Station** stops the services and exits.

Linux uses AppIndicator/StatusNotifier with a dedicated GTK loop. GNOME may require an AppIndicator extension; KDE Plasma normally supports it. If a working tray is unavailable, the application keeps the window visible and explains the problem. `gdbus` must be in `PATH`.

Settings are stored in `settings.json` under the user directory supplied by `directories::ProjectDirs`, usually `%APPDATA%\NX2Station\NX2Station\config` on Windows and `~/.config/nx2station` on Linux. Ports are fixed and old saved port values are ignored.

## Scripts

NX2 Station carries a built-in catalog of optional per-device scripts. The catalog is available on first launch and follows the binary version on restart. A local `scripts.yaml` can customize it. The application looks first beside the executable, then next to `settings.json` in the configuration directory (for example `~/.config/nx2station/scripts.yaml` on Linux). If the selected file is invalid, the app reports the error and uses the built-in catalog.

Each device row gains a **Scripts** button, before the **...** menu, listing the visible scripts, one entry per command (see [`scripts.yaml` format](#scriptsyaml-format)): a script with several commands shows each as `Script name - Command name`, a flat script shows its name alone. Each entry offers **Run** and **Update and run** (the latter refreshes the downloaded project via its stored ETag before running). The chosen command runs against that row's IPv4 address. The first time you run a script from a given **source**, a confirmation names the source and warns that it will **download and run third-party code on this computer with your privileges**; choose **Run** to proceed or **Cancel** to abort. A source you confirm is remembered in `settings.json` (`confirmed_sources`) and is not asked again. A resizable **Console** panel appears under the device table while a script runs: it shows the run's label, its live output, and a **Stop** button that terminates the whole process tree (a stopped run ends in a neutral **Stopped** state, not a failure). Quitting the application also stops an active run. Only one script runs at a time; the **Scripts** buttons are disabled while a run is active. A chain may pause on a wait gate: the console keeps streaming and a prompt offers **Continue** or **Stop**, and when the gate names an `expect`, the chain continues on its own as soon as the expected text appears in the previous command's output. A chain may also pause on an instruction page rendered from a markdown subset: the page is shown in the waiting area, links open the browser, and **Continue**/**Stop** resume or abort the run. Scripts run on **Linux, macOS and Windows**; on other platforms a run is refused. On **Windows the application runs elevated (Administrator)**, so a script's third-party code runs with Administrator privileges.

Runtimes (Node.js and Python) can be **reused from the system** or kept **private to the application**. By default, when a script declares a minimum Node version, a **compatible system Node is reused** if one is present (its major version is high enough and `npm` is available), and when it declares a minimum Python version, a **compatible system Python is reused** if one is present (its version is high enough and `pip` works), so nothing is downloaded. Otherwise a **private** runtime is downloaded on first use into the application's private data directory and never installed system-wide. The private Python is currently CPython 3.12.16 from Astral's `python-build-standalone` builds, pinned at build time with a SHA-256 checksum that CI verifies against the upstream release. The **Settings** window has a **Always download dedicated runtimes (ignore installed Node.js / Python)** checkbox that forces the private runtimes even when compatible system ones exist; it is persisted in `settings.json` (`force_standalone`) and takes effect at the next script launch. The Console logs which runtime was chosen. Runtime provisioning runs on **Linux, macOS and Windows**.

A Python script runs in its own virtual environment beside its project, at `projects/<script-id>.venv/` in the private data directory: a `pip install` in `pre-exec` lands there, and on the phases' `PATH` the `python` and `pip` commands resolve into it. The venv survives the **Update and run** action, which only re-extracts the project tree, and is reused as-is on later runs with the same interpreter; it is recreated when the interpreter changes or when its pip stops answering, with one `ensurepip` repair attempt when a freshly created venv lacks a working pip. A system Python that cannot create a venv (Debian/Ubuntu without the `python3-venv` package) triggers an automatic fallback: the Console logs it and the private Python is provisioned instead.

> **Security:** a script runs arbitrary third-party code with your user privileges. Only add scripts from sources you trust, and review what each `exec` command does. The package tools write to your home directory like any local build: npm's cache under `~/.npm`, pip's HTTP cache under `~/.cache/pip` and pip's config under `~/.config/pip`.

### `scripts.yaml` format

A script needs a `name`, exactly one source (`repo` with an optional `ref`, or `zip`), and at least one `exec` command. `{IP}` in any command is replaced by the target device's IPv4 address. Fields:

- `name` - label shown in the Scripts menu.
- `repo` - Git/GitHub URL of the project; `ref` selects a branch, tag, or commit (default `HEAD`). The project is downloaded as an archive; no `git` is required.
- `zip` - alternative to `repo`: a direct URL to a `.zip` of the project. Use either `repo` or `zip`, not both.
- `node` - minimum Node.js major version the script needs (the bundled runtime must satisfy it).
- `python` - minimum Python version the script needs, as a quoted `"major.minor"` string (e.g. `"3.11"`); the bundled runtime must satisfy it. An unquoted `3.10` is rejected: YAML would read it as the number 3.1.
- `pre-exec`, `exec`, `post-exec` - one command, or a list of commands run in order. A non-zero exit stops the chain. Written directly on the entry (the flat form), they make one implicit command the menu shows under the script's name alone.
- `commands` - alternative to the flat phases: a list of named commands, so one repository can offer several actions. Each command has a `name` (unique in the script, not blank), an optional `dir` working directory, and its own `pre-exec`, `exec` (required) and `post-exec`. The Scripts menu of the desktop window and of the web page lists one entry per visible command, labelled `Script name - Command name`, and a repository's commands share one project tree, one ETag update and one confirmation. An entry defining both `commands` and the flat phases is rejected, and so is an empty `commands`.
- `confirm`, `expect`, `error` - a wait gate written as a mapping `{ confirm: <text>, expect: <text>, error: <text> }` instead of a command line. At least one of `confirm` or `expect` is required; `expect` without `confirm` requires `error`. A gate must directly follow a command line (the first step of a chain or another gate is a load error; phase boundaries do not reset this). `{IP}` is substituted into all three texts. `expect` is searched as a plain case-sensitive substring in the previous command's stdout and stderr; when it is found the chain continues automatically, otherwise the run fails with `error` when there is no `confirm`, or prompts with `confirm` offering **Continue** (run the next command anyway) and **Stop**.
- `page` - an instruction page written as a mapping `{ page: <markdown> }` instead of a command line. The markdown subset supports 1-3 `#` headings, paragraphs (consecutive lines join), `- `/`* ` bullets, fenced ```` ``` ```` code blocks (an info string such as ```` ```yaml ```` is accepted and ignored), `**bold**`, `` `code` ``, and `[text](url)` links; unknown constructs stay plain text. A page may appear anywhere in the phase lists, including as the first step and consecutively; it resets the wait-step placement rule, so a gate directly after a page is a load error. Page links must be `http://` or `https://` (case-insensitive); any other scheme is a load error naming the URL. A blank page is a load error. `{IP}` is substituted into the page text.
- `visible` - set to `false` to keep a script out of the menu (default `true`); it covers all the script's commands.

Inside `commands`, a phase is one line, a list of lines, or a list of mappings that each name a line's working directory: `{ cmd: npm run build, dir: sub }`. A `dir` is relative to the project root and must stay inside it: `..` components, absolute paths, Windows drive prefixes and empty components are rejected at load, with an error naming the script and the command. The command's `dir` applies to all its lines, and a line's own `dir` overrides it. The flat form takes plain lines, gates and pages, but no `dir` mappings: the `dir` fields belong to `commands`.

The built-in catalog is defined in [`scripts.example.yaml`](scripts.example.yaml). In your local `scripts.yaml`, omit `id` to add a script or set it to a built-in ID (such as `civswitchfs`) to supply a complete replacement. Use a top-level `disabled: [civswitchfs]` to disable a built-in entry. Unchanged entries copied from a known older example follow the current catalog. Edited legacy entries matching a built-in source, including its ref, override it. The local YAML stays intact on disk.

The following local configuration demonstrates script fields. The built-in definitions are in the catalog linked above.

```yaml
scripts:
  # Run a project straight from its Git repository.
  - name: CivSwitchFS
    repo: https://github.com/ItsNerisma/CivSwitchFS
    ref: main                   # branch, tag, or commit; defaults to HEAD
    node: 20                    # minimum Node.js major version required
    pre-exec: npm install       # runs before exec; a list is allowed too
    exec: npm run send -- {IP}  # {IP} becomes the device's IPv4 address

  # The kaiHEN fork as three named commands, straight from its README:
  # persisting the whole chain (upstream's recommended path), sending
  # the FS payload alone, and the manual boot. "Boot kaiHEN manually"
  # opens on a launch page (SD card prerequisites and brick-risk caution)
  # and then carries a wait gate between the exploit and the launcher:
  # with "expect", the chain continues on its own once the success line
  # appears in the exploit's output, and "confirm" is the prompt shown
  # when it does not (Continue runs the launcher anyway, Stop aborts).
  # Hidden variant (visible: false): parsed but kept out of the Scripts
  # menu - flip the flag to use it. kaihen.mjs looks for the unpacked
  # kaiHEN release at ../kaiHEN-20261117.1 from the project root, its
  # default; add --dir if yours lives elsewhere. The console and SD card
  # prerequisites are the README's, not the script's.
  - name: kaiHEN
    repo: https://github.com/s8n/CivSwitchFS-kaiHEN
    ref: slop
    node: 20
    visible: false
    commands:
      - name: Persist chain
        pre-exec: npm install
        exec: npm run persist:chain -- {IP}
      - name: Send payload
        pre-exec: npm install
        exec: npm run send -- {IP}
      - name: Boot kaiHEN manually
        pre-exec: npm install
        exec:
          - page: |
              ## SD card preparation
              On top of the usual CivSwitch setup you need:
              - the kaiHEN release unpacked on your computer, in the SD-shaped
                layout (`/kaihen/bin/bootstrap.bin`, `/hbmenu.nro`, ...)
              - a microSD card (fat32 or exfat) inserted in the console;
                the first run copies hbmenu and the HEN programs to it
              Beware that the fs vuln can be risky and may corrupt things
              like your save file: read the upstream BRICK_RISKS doc before
              continuing.
              Details and updates: [CivSwitchFS-kaiHEN](https://github.com/s8n/CivSwitchFS-kaiHEN)
          - npm run send -- {IP}
          - confirm: 'Wait for "You just Civ Sevened"'
            expect: "You just Civ Sevened"
          - node tools/kaihen.mjs {IP} --dir ../kaiHEN-20261117.1
```

## Protocol behavior

DNS supports UDP and TCP. A queries for these domains and their subdomains return the advertised IPv4 address; AAAA and unsupported record types receive an empty answer. Names on the built-in ban list are answered with the sinkhole answer, ahead of any rule (see [Banned domains](#banned-domains)). Other domains are refused, except names a DNS rule allows: those are relayed to the host machine's resolver and answered with the upstream's reply, verbatim (see [Controlled DNS forwarding](#controlled-dns-forwarding)).

- `ctest.p01.ctest.srv.nintendo.net`
- `ctest-ipv6.p01.ctest.srv.nintendo.net`
- `ctest.cdn.nintendo.net`
- `conntest.nintendowifi.net`

HTTP accepts the exact hostnames above. `GET /` returns `200 OK`, `X-Organization: Nintendo`, and body `ok`. `HEAD /` returns the same headers without a body. Other paths or hosts return 404; unsupported methods return 405. Connections are limited to 64 clients, requests to three seconds, and HTTP headers to 8 KiB.

## Banned domains

The DNS responder also blocks a built-in list of Nintendo domains, maintained by [90DNS](https://gitlab.com/a/90dns), ahead of your own rules: a banned name is never relayed and never receives a real address. Its sinkhole answer is `0.0.0.0` for A queries, `::` for AAAA queries, and a clean empty answer (rcode 0) for every other record type. Each entry is a plain domain that blocks its whole zone, subdomains included: `nintendo.com` also covers `www.nintendo.com`. The traffic window shows the result `Banned`, counted in **Others**.

The rules dialog shows the live list's entry count and its update date, read-only and searchable, so a **Banned** result can be checked against what 90DNS blocks.

Every decoded name is answered in this order: the four Nintendo test hosts above keep their local rewritten answer, even though 90DNS's own list contains the ctest and conntest names; then a banned name receives the sinkhole answer; then the first matching DNS rule relays to the upstream (see [Controlled DNS forwarding](#controlled-dns-forwarding)); every other name is refused (`REFUSED`).

The list is kept in `banned-domains.txt` in the configuration directory, next to `settings.json` (for example `~/.config/nx2station/banned-domains.txt` on Linux): one domain per line, with `#` comments. The application writes the file itself, but a hand edit is read too: at startup every line is trimmed and lowercased, and anything that is not a plain domain is ignored. When the file is missing or holds nothing usable, the application falls back to the 90DNS list embedded in the binary at build time (43 domains), so blocking works from the very first run.

At every startup, a background thread conditionally fetches 90DNS's Unbound configuration (`https://gitlab.com/a/90dns/-/raw/master/Unbound/90dns.conf`), sending the ETag stored in `settings.json` (`banned_etag`). A 304 means the upstream is unchanged: the file on disk is kept exactly as it is, so hand edits survive. When the upstream changes, the fresh domains are written to the file, under a short header naming the source and the license, and the live list is swapped at once. Every failure, such as no network, a fetch or write error, or a body that is not UTF-8 or holds no valid domain, keeps the current list, so a failed update is never worse than no update.

The new ETag reaches `settings.json` on the next interface pass. One known edge: if the update completes while the window is hidden and the application is quit before any pass, the ETag is not stored and the next launch fetches the list unconditionally, receiving the same content. The list itself is not lost in that case: the updated file was already written to disk.

The list comes from [90DNS](https://gitlab.com/a/90dns) and is used under its [license](https://gitlab.com/a/90dns/-/blob/master/LICENSE); the embedded fallback is an extraction of the same Unbound configuration, dated 2026-11-20.

## Controlled DNS forwarding

By default, the DNS responder answers only the four Nintendo test domains above, sinkholes the names on the built-in ban list (see [Banned domains](#banned-domains)), and refuses every other name. **DNS rules** optionally let chosen names through instead: a matching query is relayed to the DNS resolver of the PC running the application, and the upstream's reply is returned to the device unchanged. The Nintendo test hosts stay local whatever the rules say: they keep their rewritten answer and are never forwarded.

Rules are stored in `settings.json` (`dns_rules`) and take effect immediately, without restarting the services: the server re-reads the shared rule list for every query. A rule is one of three shapes:

- a plain domain, such as `example.com`, matches only that exact name;
- the same plain domain with its **Include all subdomains** checkbox also matches every name below it, such as `www.example.com`;
- a `*` matches exactly one whole label: `*.github.com` matches `api.github.com`, but neither `github.com` nor `a.b.github.com`.

The checkbox only appears while the pattern is a plain domain: a wildcard ignores the flag, and saving a wildcard rule clears it.

Rules are created from two places:

- each refused DNS row in a device's traffic window offers **Allow**, and its right-click menu offers **Allow this domain**; the dialog opens prefilled with the refused domain, which you can edit into a pattern before saving. The dialog appears in the traffic window, and a refusal (invalid pattern, duplicate) is explained under the field;
- the **DNS rules** button above the **Devices** table, which names its live rule count, opens the rules dialog: the scrolling rule list, an **Add** button beside the field, a **Close** button, and a read-only summary of the built-in 90DNS block list (size and update date, searchable) that explains the **Banned** results. The refusal of a bad pattern shows under the field itself. A rule can be written before any device ever asks, so a name can be pre-authorized; removals are immediate, so nothing pretends to be cancellable.

Allowed names are resolved by the host machine's real DNS. The system resolvers are discovered automatically: the IPv4 `nameserver` entries of `/etc/resolv.conf` on Linux and macOS, the network adapters' IPv4 DNS servers on Windows. A query is relayed verbatim, UDP with one retry, or DNS-over-TCP as a single attempt when it arrived over TCP, and the upstream's reply is returned to the device unchanged: AAAA answers, CNAME chains, and EDNS options are preserved as received. A relay is bounded and never blocks the listener.

The advanced options of the services card hold the **DNS for allowed domains** field. It forces one specific resolver for allowed names and applies immediately, like the rules. It accepts an IP address, `ip:port`, or `[address]:port` for IPv6; empty means automatic discovery (the hint says so), and an invalid value is refused rather than saved, with the reason under the field once it loses focus.

Loop protection: the application never relays to its own address, and a relayed query seen again within ten seconds, with the same client IP, transport, query id, record type, and name, is cut with a SERVFAIL (`Relay loop`); the A and AAAA queries of one name, and the TCP retry of a truncated answer, relay normally. An upstream that stays silent answers SERVFAIL (`Upstream unavailable`). Both count in **Others**. A successful relay counts in **DNS successes** with the result `Forwarded`.

> **Security:** allowing a domain opens controlled Internet access for the device on your network. The name is resolved by your machine's own resolver, unmodified, and nothing is filtered beyond the rules themselves. Only allow names you want that device to reach.

## Troubleshooting and verification

A permission error is different from an occupied port. On Windows, use the release build with UAC; on Linux, check Polkit authorization or `CAP_NET_BIND_SERVICE`. On macOS, if listening on a specific IP fails with `permission denied`, return to `0.0.0.0` if listening on all interfaces suits your network. This reserved-port behavior is implemented in the [Apple XNU source](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/netinet/in_pcb.c).

If a port is occupied, select the PC's specific LAN address in **Listen on** (advanced options) instead of `0.0.0.0`. For example, libvirt's DNS on `192.168.122.1:53` can conflict with listening on every interface. Inspect Linux listeners with:

```sh
ss -lunp 'sport = :53'
ss -ltnp '( sport = :53 or sport = :80 )'
ps -eo user,pid,args
```

Only stop another service if you understand its purpose. For example, `sudo virsh -c qemu:///system net-destroy default` stops libvirt's default virtual network and disconnects its guests; stopping the daemon alone may leave its `dnsmasq` process running.

Windows startup logs are written to `%LOCALAPPDATA%\NX2Station\startup.log`, or a temporary `nx2station-startup-<pid>.log` if that directory is unavailable. They include startup steps, the graphics adapter, and errors. Rust errors and panics can display a native dialog even before the GUI opens. Failures in the Windows loader before the application starts cannot be recorded there. An old build requiring `VCRUNTIME140.dll` can be replaced with a current release build or supplied with the [official Visual C++ x64 Redistributable](https://aka.ms/vc14/vc_redist.x64.exe).

With services running, adapt the address and check:

```sh
nslookup ctest.cdn.nintendo.net 192.168.1.27
curl --noproxy '*' --resolve ctest.cdn.nintendo.net:80:192.168.1.27 -i http://ctest.cdn.nintendo.net/
```

Expect the advertised IP from DNS, then HTTP status 200, the Nintendo header, and `ok`. In PowerShell, use `curl.exe` to avoid the `curl` alias. If the console is absent from the Devices table, check the selected network interface, firewall, console DNS settings, and client isolation on the access point.

## Build and test

Install stable Rust and Cargo. The first build needs Internet access to download dependencies; the compiled application works offline. The DNS/HTTP core uses only Rust's standard library.

### Windows

Install the MSVC Rust toolchain and Visual Studio C++ build tools (**Desktop development with C++**):

```powershell
cargo build --release
.\target\release\nx2-station.exe
```

Keep `.cargo/config.toml`, `build.rs`, and `assets/windows.manifest` with the sources: release MSVC builds statically link the C/C++ runtime and embed the UAC `requireAdministrator` manifest. Development and test executables do not request UAC elevation. Release builds have no console window.

### Linux

On Debian/Ubuntu:

```sh
sudo apt install build-essential pkg-config libgtk-3-dev libayatana-appindicator3-dev libglib2.0-bin pkexec libcap2-bin
cargo build --release
./target/release/nx2-station
```

On Arch Linux, install `base-devel`, `pkgconf`, `gtk3`, `libayatana-appindicator`, `glib2`, `polkit`, and `libcap`. Package names vary by distribution. Linux binaries are dynamically linked; build locally if an archive's glibc or system library requirements do not match your system.

To grant the privileged-port capability manually:

```sh
sudo setcap cap_net_bind_service=+ep target/release/nx2-station
./target/release/nx2-station
```

### macOS

Install the Xcode Command Line Tools and stable Rust, then build on the target Mac:

```sh
xcode-select --install
cargo build --release
./target/release/nx2-station
```

Release archives provide the ad hoc signed `.app` bundle; a local Cargo build produces the executable. macOS 11 or later is required.

### Checks

```sh
cargo fmt --check
cargo test --no-default-features
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```

For core checks without crates.io access:

```sh
./scripts/test-core.sh          # all core tests, including loopback sockets
./scripts/test-core.sh --pure   # tests without opening sockets
```

`scripts/check-windows-build.ps1` checks a Windows release build's imports and administrator manifest with the Visual Studio tools and Windows SDK installed. The `.github/workflows/ci.yml` workflow builds all five native targets and publishes their archives and `SHA256SUMS` in a GitHub Release only when a strict `vX.X.X` tag matching the `Cargo.toml` version is pushed. Branch and pull request events do not trigger builds or release publication. Compilation and automated checks do not replace testing the GUI, tray, graphics drivers, or console on target hardware.

To publish version `0.2.0` after reviewing the code and Cargo version, a maintainer can run (replace `TeslaFr` with your remote name if needed):

```sh
git tag v0.2.0
git push TeslaFr v0.2.0
```

## Docker and the web page

NX2 Station also runs without a window, as a server driven from a web page: the same services, devices, traffic, DNS rules, hidden domains, scripts and settings as the desktop application, in the same twelve languages. The page adapts to the screen, from a phone to a 4K monitor, in light or dark.

```sh
docker compose up -d        # builds the image, then starts it
# then open http://<address of the machine>:8080
```

`docker-compose.yml` uses the host's network (`network_mode: host`), which is the simple and recommended setup on Linux: the program sees the machine's real addresses and each console's own address. DNS + HTTP start with the container; the settings, the ban list, `scripts.yaml` and the scripts' runtimes live in the `/data` volume.

| Variable | Effect |
| --- | --- |
| `NX2_PASSWORD` | Asks for this password on the page (HTTP Basic, any user name). Without it the page is open to anyone who can reach port 8080: keep it on a network you trust. |
| `NX2_WEB_ADDR` | Where the page listens; `0.0.0.0:8080` by default. |
| `NX2_ANSWER_IP` | The address consoles must use as their DNS. Needed when the container has its own network (Docker Desktop on Windows or macOS), where nothing inside can see the host's address. |
| `NX2_AUTOSTART=0` | Do not start DNS + HTTP with the program. |

Without host networking, publish ports `53/udp`, `53/tcp`, `80/tcp` and `8080/tcp` and set `NX2_ANSWER_IP`; the commented block of `docker-compose.yml` shows how. Every console may then appear under the address of Docker's gateway, as a single device.

The same server runs outside Docker: `cargo build --release --no-default-features --features web --bin nx2-station-web`. Ports 53 and 80 need the usual privileges. The page is plain HTTP: it sends the password in clear, like any Basic authentication without TLS.

## License and attribution

MIT; see [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

GUI libraries: [eframe](https://github.com/emilk/egui) and [tray-icon](https://github.com/tauri-apps/tray-icon). Permission/build references: [Rust static C runtimes](https://doc.rust-lang.org/reference/linkage.html#static-and-dynamic-c-runtimes), [Microsoft UAC manifests](https://learn.microsoft.com/en-us/windows/win32/secbp/running-with-administrator-privileges/), and [pkexec/Polkit](https://www.freedesktop.org/software/polkit/docs/master/pkexec.1.html).
