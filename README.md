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
- "Show me my squad's injuries and the contracts that run out this season."
- "Dry-run setting Isak's finishing to 20, then apply it." (needs writes turned on)
- "Undo the last change."

## Read-only by default

The server opens the game for **reading only**. To let the AI edit, add `--allow-writes` to the server's
arguments in your MCP client's config, or set the environment variable `FMLIBRE_MCP_ALLOW_WRITES=1`.
`fm_status` tells the AI which mode it is in.

## Install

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

After changing an app's config, restart the app.

### Claude Desktop

**Settings → Developer → Edit Config**, then add:

```json
{
  "mcpServers": {
    "fm27": {
      "command": "C:\\path\\to\\fmlibre-mcp.exe",
      "args": ["--allow-writes"]
    }
  }
}
```

Quit Claude Desktop fully (from the tray) and reopen it.

### Claude Code

```sh
claude mcp add fm27 -- C:\path\to\fmlibre-mcp.exe --allow-writes
```

### ChatGPT desktop app and Codex

The ChatGPT desktop app, Codex CLI and the Codex IDE extension share one config file,
`%USERPROFILE%\.codex\config.toml` (`~/.codex/config.toml` on macOS). Add:

```toml
[mcp_servers.fm27]
command = 'C:\path\to\fmlibre-mcp.exe'
args = ["--allow-writes"]
```

Single quotes keep the backslashes as they are. Or let Codex write it:

```sh
codex mcp add fm27 -- C:\path\to\fmlibre-mcp.exe --allow-writes
```

In the ChatGPT desktop app you can also add it under **Settings → MCP servers**: choose **STDIO**, then give
the path as the command and `--allow-writes` as an argument.

### Gemini CLI

Edit `%USERPROFILE%\.gemini\settings.json` (`~/.gemini/settings.json` on macOS):

```json
{
  "mcpServers": {
    "fm27": {
      "command": "C:\\path\\to\\fmlibre-mcp.exe",
      "args": ["--allow-writes"]
    }
  }
}
```

Type `/mcp` in Gemini CLI to check that the `fm_` tools are listed.

### Other apps

Most MCP apps take the same three things: a name (`fm27`), the command (the path to `fmlibre-mcp.exe`), and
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

Nation names come from the game itself, in the language FM is set to (Sweden is 瑞典 when FM runs in
Chinese). The AI can look them up with `fm_list_nations`.

## Tools

| Group | Tools |
|---|---|
| Connect and status | `fm_connect`, `fm_status`, `fm_reload`, `fm_allow_unknown_build` |
| Search | `fm_search_players`, `fm_search_staff`, `fm_search_clubs`: filters for position, age, CA/PA, nation, club, free agents, contract end, attribute ranges; sorting |
| Read | `fm_get_player`, `fm_get_staff`, `fm_get_club`: full profiles. `fm_list_fields`, `fm_read_values`: every editable field, as shown in game (attributes 1–20, dates YYYY-MM-DD, money in pounds) |
| Write | `fm_set_values`: one player, staff member or club, or up to 1000 at once; `dryRun` previews |
| Actions | `fm_extend_contract`, `fm_heal_player`, `fm_lift_bans`, `fm_prevent_retirement`, `fm_get_names`, `fm_rename` |
| Lookup | `fm_list_nations` |
| History | `fm_change_log`, `fm_undo` |

Transfers, staff moves, freezes, national teams and competitions are in the FMLibreEditor app but not here yet.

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
| 0.1.1 | v0.5.6 | Steam 26620374, 26797085; Game Pass 0.9.2524.0, 0.9.2562.0; macOS | Windows, Steam build 26797085 |
| 0.1.0 | v0.5.4 | Steam 26620374 | Windows, Steam build 26620374 |

Game builds are recognised through FMLibreEditor's build profiles. When FM27 updates, this server needs a
release built against a newer FMLibreEditor tag. Until then, it only reads.

FMLibreEditor's core has no API stability promise. Updating to a new tag means moving the tag in
`Cargo.toml`, fixing anything that changed, and testing against the game.

Not tested yet: Game Pass and macOS.

## Credits and license

All the work of finding and safely editing FM27's data is [FMLibreEditor](https://github.com/tozmoz/FMLibreEditor)'s.
This project only adds an MCP layer on top. It was written with help from Claude Code, and reviewed and tested by its
author.

GPL-3.0-or-later, as FMLibreEditor, whose code it links. See [LICENSE](LICENSE).
