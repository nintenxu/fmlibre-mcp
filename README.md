# fmlibre-mcp

An MCP server that lets an AI assistant search, read and edit a running **Football Manager 27** save. It works
with any app that can run a local MCP server, including Claude, the ChatGPT desktop app, Codex and Gemini CLI
([see below](#add-it-to-your-ai-app)).

It is built on the core of [FMLibreEditor](https://github.com/tozmoz/FMLibreEditor), the open-source live
editor for FM27. It uses the same build profiles, the same safety checks before every write, and the same undo.

> **Unofficial.** This is a community project. It is not part of FMLibreEditor and is not supported by its
> maintainer: please report problems [here](../../issues), not on FMLibreEditor's tracker.

> **Don't edit with this server and the FMLibreEditor app at the same time.** They don't know about each
> other's changes, and the app's Changes view doesn't show edits made through this server. Reading with
> both at once is fine.

## What you can ask

- "Who are the best U21 strikers with at least 15 finishing and pace, under contract until 2028?"
- "List the 10 left-backs with the highest PA for me."
- "Find left-backs under 23 worth less than £15m, cheapest first."
- "Which of my under-19s have professionalism and determination of 15 or more?"
- "Find right-backs under 25 with a Spanish or Portuguese passport, including second nationalities."
- "List every player Liverpool owns, including the ones out on loan."
- "Show me newgen goalkeepers under 20 with potential ability of 140 or more."
- "Preview setting my striker's finishing to 20, then apply it." (needs writes turned on)
- "Undo the last change."

## Read-only by default

The server opens the game for **reading only**. To let the AI edit, turn on **Allow edits** in the Claude
Desktop extension's settings, or add `--allow-writes` to the server's arguments in your AI app's config, or set
the environment variable `FMLIBRE_MCP_ALLOW_WRITES=1`.
`fm_status` tells the AI which mode it is in.

## Install

### Download

Each [release](../../releases/latest) has:

- **`fmlibre-mcp.mcpb`**: a Claude Desktop extension, the easiest way to install it in Claude Desktop
  ([see below](#claude-desktop)). It holds both the Windows and the macOS server.
- **`fmlibre-mcp-windows-x64.exe`** and **`fmlibre-mcp-macos-arm64`**: the server on its own, for any other AI
  app. Save it anywhere; the setup below points your app at it. The macOS build is for Apple silicon Macs.

The files are not code-signed, so Windows SmartScreen or your antivirus may warn about them. Building from
source avoids that.

### Build from source (Windows)

You need [Git](https://git-scm.com/download/win), [Rust](https://rustup.rs), and
[Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with
**Desktop development with C++**.

```powershell
git clone https://github.com/nintenxu/fmlibre-mcp
cd fmlibre-mcp
cargo build --release
# -> target\release\fmlibre-mcp.exe
```

Or run `build-windows.ps1`, which checks the tools, builds, and prints the config snippet.

On macOS, use the same steps with Xcode's command-line tools instead of Visual Studio Build Tools.

## Add it to your AI app

The server is a local program that your AI app starts by itself, talking [MCP](https://modelcontextprotocol.io)
over stdio. Any app that can run a **local (stdio) MCP server** can use it. In every example below, replace the
path with where your `fmlibre-mcp.exe` is. Leave out `--allow-writes` to stay read-only.

The examples name the server `fmlibre-mcp`. Earlier versions of this README used `fm27`; a config that still says
`fm27` keeps working, since the name is only a label in your own config.

After changing an app's config, restart the app.

### Claude Desktop

**Easiest: install the extension.**

1. Download `fmlibre-mcp.mcpb` from the [latest release](../../releases/latest).
2. Double-click it, or in Claude Desktop go to **Settings → Extensions → Advanced settings → Install
   Extension** and pick the file.
3. Edits are off by default. To let Claude change your save, open the extension's settings and turn on
   **Allow edits**.

Claude Desktop warns that extensions can access everything on your computer. That warning is the same for every
extension. This one reads and (with **Allow edits** on) writes the memory of the running FM27 process, and reads
Steam's install record for FM27 to tell which game build you have. It uses no network and opens no other files.
The source is all in this repository.

**Or add it by hand** in **Settings → Developer → Edit Config**:

```json
{
  "mcpServers": {
    "fmlibre-mcp": {
      "command": "C:\\path\\to\\fmlibre-mcp.exe",
      "args": ["--allow-writes"]
    }
  }
}
```

Quit Claude Desktop fully (from the tray) and reopen it. If `fmlibre-mcp` doesn't appear under **Settings →
Developer** after that, use the extension instead (see [Troubleshooting](#troubleshooting)).

### Claude Code

```sh
claude mcp add fmlibre-mcp -- C:\path\to\fmlibre-mcp.exe --allow-writes
```

### ChatGPT desktop app and Codex

The ChatGPT desktop app, Codex CLI and the Codex IDE extension share one config file,
`%USERPROFILE%\.codex\config.toml` (`~/.codex/config.toml` on macOS). Add:

```toml
[mcp_servers.fmlibre-mcp]
command = 'C:\path\to\fmlibre-mcp.exe'
args = ["--allow-writes"]
```

Single quotes keep the backslashes as they are. Or let Codex write it:

```sh
codex mcp add fmlibre-mcp -- C:\path\to\fmlibre-mcp.exe --allow-writes
```

In the ChatGPT desktop app you can also add it under **Settings → MCP servers**: choose **STDIO**, then give
the path as the command and `--allow-writes` as an argument.

### Gemini CLI

Edit `%USERPROFILE%\.gemini\settings.json` (`~/.gemini/settings.json` on macOS):

```json
{
  "mcpServers": {
    "fmlibre-mcp": {
      "command": "C:\\path\\to\\fmlibre-mcp.exe",
      "args": ["--allow-writes"]
    }
  }
}
```

Type `/mcp` in Gemini CLI to check that the `fm_` tools are listed.

### Other apps

Most MCP apps take the same three things: a name (`fmlibre-mcp`), the command (the path to `fmlibre-mcp.exe`), and
optionally the argument `--allow-writes`. Look for "MCP servers" in the app's settings or docs, and pick the
local / stdio kind of server.

### Choosing a model

The server works with any model, but the AI has to pick the right tools and read their answers, so stronger
models do much better. Small local models may call tools with wrong arguments; the server then refuses the call
and writes nothing.

## Use

1. Start FM27 and load a save.
2. Ask your AI app. It connects on its first tool call.
3. Changes show in game after you press **Continue**.

If you load another save, the server refuses to write until the AI calls `fm_reload`.

Nation names come from the game itself, in the language FM is set to. The AI can look them up with `fm_list_nations`.

## Tools

| Group | Tools |
|---|---|
| Connect and status | `fm_connect`, `fm_status`, `fm_reload`, `fm_allow_unknown_build` |
| Search | `fm_search_players`, `fm_search_staff`, `fm_search_clubs`: filters for position, age, CA/PA, nation, club, free agents, contract end, attribute and personality ranges, transfer value; sorting. Player rows include the transfer value and whether the player is not for sale. |
| Read | `fm_get_player`, `fm_get_staff`, `fm_get_club`: full profiles. `fm_list_fields`, `fm_read_values`: every editable field, as shown in game (attributes 1–20, dates YYYY-MM-DD, money in pounds) |
| Write | `fm_set_values`: one player, staff member or club, or up to 1000 at once; `dryRun` previews |
| Actions | `fm_extend_contract`, `fm_heal_player`, `fm_lift_bans`, `fm_prevent_retirement`, `fm_get_names`, `fm_rename` |
| Lookup | `fm_list_nations` |
| History | `fm_change_log`, `fm_undo` |

Transfers, staff moves, freezes, national teams and competitions are in the FMLibreEditor app but not here yet.

**Transfer value.** Players' rows and profiles include `transferValue`, the value the game puts on them, in
pounds: the game's own valuation. It is empty for players who are **not for sale** (`notForSale`)
and for the few the game gives no value, such as this year's youth intake. A search with a value limit leaves both
out. `askingPrice` in a profile is a price the club sets itself, which most clubs never do.

**Personality filters.** Searches can filter on the eight personality values (professionalism, ambition,
pressure, adaptability, loyalty, sportsmanship, temperament, controversy) as well as on attributes. Personality is
read from the game for each candidate, so combine it with other filters: a search of every player in the game by
personality alone can take a few seconds.

**Second nationalities.** Player rows include `secondNations`, the nationalities a player holds besides his
first, for questions such as EU or national-team eligibility. With `includeSecondNationalities`, the `nation`
filter matches them too. Like personality, they are read from the game per player, so combine that filter with
others.

**Newgens.** `madeByGame: true` finds only players the game generated (newgens, such as youth intakes), and
`false` only the database's own, real players. Player rows say which with `madeByGame`.

**Owned players and loans.** `ownedByClubUid` finds the players a club owns: those at the club and those it has
out on loan, but not players on loan at it from other clubs. (`clubUid` finds everyone at a club right now,
loanees included.) Player rows include `loan`, saying who owns the player and where he is on loan until when, or
empty when he isn't on loan. Both read each player's loan from the game.

**Short profiles.** `fm_get_player` and `fm_get_staff` return one object, with attributes as their 1-20 values.
An outfield player's goalkeeping attributes are left out. With `raw`, attributes come as stored (0-100) beside
their 1-20 values, goalkeeping ones included.
All tools answer in compact JSON, without indentation, which the AI reads just as well in less space.

**Names beside codes.** Where a profile holds a code (squad status, contract type, contract clauses, staff
jobs, and whether a reason a player is unhappy is one he has raised or keeps to himself), a name now comes beside
it, such as `"kind": 0, "name": "Minimum fee release clause"`. The lists of names are FMLibreEditor's, copied from
v0.5.6. The reasons themselves are still codes for now.

**Mistyped names are refused.** A parameter or attribute the server doesn't know gives an error that lists the
ones it does, instead of being ignored. So the AI can correct itself rather than report "no results".

## Safety

- Use offline, single-player saves only. Back up your save before big edits.
- Every write goes through FMLibreEditor's `Session`. Nothing is written when:
  - the game build has no FMLibreEditor profile (unless the user allows it with `fm_allow_unknown_build`);
  - a safety check fails;
  - the object no longer belongs to the same person;
  - the value is outside the field's range;
  - the game has loaded another save since the data was read.
- Every value is read back after it is written.
- The undo history is kept in memory only, so it is lost when your MCP client restarts the server.
- **"Opened read-only" on Windows:** run your MCP client as the same user as FM, or as administrator.
- Antivirus software sometimes flags tools that read another program's memory.

## Compatibility

| fmlibre-mcp | FMLibreEditor core | Game builds with a profile | Tested on |
|---|---|---|---|
| 0.1.4 | v0.5.6 | Steam 26620374, 26797085; Game Pass 0.9.2524.0, 0.9.2562.0; macOS | Windows, Steam build 26797085 |
| 0.1.3 | v0.5.6 | Steam 26620374, 26797085; Game Pass 0.9.2524.0, 0.9.2562.0; macOS | Windows, Steam build 26797085 |
| 0.1.2 | v0.5.6 | Steam 26620374, 26797085; Game Pass 0.9.2524.0, 0.9.2562.0; macOS | Windows, Steam build 26797085 (Claude Desktop extension, MSIX install) |
| 0.1.1 | v0.5.6 | Steam 26620374, 26797085; Game Pass 0.9.2524.0, 0.9.2562.0; macOS | Windows, Steam build 26797085 |
| 0.1.0 | v0.5.4 | Steam 26620374 | Windows, Steam build 26620374 |

Game builds are recognised through FMLibreEditor's build profiles. When FM27 updates, this server needs a
release built against a newer FMLibreEditor tag. Until then, it only reads.

FMLibreEditor's core has no API stability promise. Updating to a new tag means moving the tag in
`Cargo.toml`, fixing anything that changed, and testing against the game.

Not tested yet: Game Pass and macOS.

## Troubleshooting

**Claude Desktop on Windows ignores the config file.** The installer from claude.ai installs Claude Desktop as
an MSIX package. That build keeps its files in a different place
(`%LOCALAPPDATA%\Packages\Claude_...\LocalCache\Roaming\Claude\`), and on some installs it doesn't start
servers from `claude_desktop_config.json` at all: nothing shows under **Settings → Developer** and no log is
written. Install the `.mcpb` extension instead, which works on these installs.

**The extension is installed but its server doesn't start (Windows).** On some fresh MSIX installs, Claude
Desktop gives the server a path that only exists inside its own package. To fix it, quit Claude Desktop, run
this once in PowerShell, then install the extension again:

```powershell
New-Item -ItemType Directory -Path "$env:APPDATA\Claude\Claude Extensions" -Force
```

**`fm_status` says the game is opened read-only, but Allow edits is on.** Run Claude (or your AI app) as the same
Windows user as FM27. The Game Pass build of FM27 may need the AI app to run as administrator.

**`fm_status` says the build has no profile.** FM27 has been updated and this server hasn't caught up yet. It can
still read; edits come back with the next release.

## Credits and license

All the work of finding and safely editing FM27's data is [FMLibreEditor](https://github.com/tozmoz/FMLibreEditor)'s.
This project only adds an MCP layer on top. It was written with help from Claude Code, and reviewed and tested by its
author.

GPL-3.0-or-later, as FMLibreEditor, whose code it links. See [LICENSE](LICENSE).
