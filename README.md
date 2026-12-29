# dgx-core

A plain-text planner and notes for the shell and Neovim, loosely inspired by
Emacs' org-mode but with its own simple syntax.

Each day has a note. Items with a date live in a calendar file and get a copy in
that day's note; changing either one changes the other. A small Rust program
does the planner work, with no dependencies.

## Quick start

Needs Rust 1.89+, Neovim 0.10+ and curl, on Linux or macOS.

```sh
git clone git@github.com:gbhdrew/dgx-core.git
cd dgx-core
./install.sh
```

The install script:

- puts the commands in `~/.local/bin`
- installs the Neovim extension as a package (no config changes needed)
- creates a starter planner in `~/dgx`

It won't replace files it didn't install unless you run it with `--force`. Set
`PREFIX` or `DGX_ROOT` to use other folders, and run it again to update.

Then start using it:

```sh
dgx                 # open today's note in Neovim
dgx add buy milk    # add a todo to today
dgx list            # list today's open todos
dgx cal             # open the calendar file
```

## How it works

- **Day notes** (`days/YYYY-MM-DD.dgx`) hold each day's todos, notes and log.
- **The calendar** (`calendar.dgx`) holds items with dates. Dated items are
  copied into the matching day's note, and edits on either side sync back.
- **Rhythm** (`rhythm.dgx`) holds items that are added to each new day, such as
  daily habits or weekday routines.
- **Notes** (`notes/`) are standalone notes, linked with `[[note links]]`.
- **Saved pages** (`saved/`) are web pages converted to notes with `dgx save`.
- **Scratch notes** (`scratch/`) are quick, untracked notes for the day.

Opening today's note with `dgx` prepares it: it syncs the calendar, adds
today's rhythm items, carries over unfinished todos from the last week, and
picks up anything waiting in the log inbox.

## Commands

| command                  | what it does                                                  |
|--------------------------|---------------------------------------------------------------|
| `dgx`                    | open today's note, made and filled in                         |
| `dgx NAME`               | open the note NAME, made when new                             |
| `dgx f` / `dgx p`        | find a note / open a saved web page                           |
| `dgx cal`                | open the calendar file                                        |
| `dgx list`               | today's open todos                                            |
| `dgx add [next] TEXT`    | add a todo in today's note (`next`: at the top)               |
| `dgx next [TEXT]`        | move a todo to the top                                        |
| `dgx done [TEXT]`        | tick a todo; a repeating one moves to its next date           |
| `dgx log TEXT`           | add a timestamped line to today's log                         |
| `dgx save URL`           | save a web page's text as a note                              |
| `scratch`                | open today's scratch note                                     |
| `timer [MIN] [LABEL]`    | a countdown in the background (`timer status`, `timer cancel`) |

`dgx` and `scratch` open Neovim. The planner logic lives in the `dgx-core`
binary; run `dgx-core` without arguments to see its full command list.

## Neovim extension

The extension works on `.dgx` files and adds bullets, folding, highlighting,
automatic saving, and a calendar sync on every save.

`<leader>` is your Neovim leader key (usually `\` unless you have changed it).
The plugin has built-in key hints: press `<leader>n` and pause to see the note
shortcuts, `<leader>j` for opening today's note or the calendar, `<leader>o`
for todo actions in a `.dgx` buffer, and `<leader>c` for calendar actions.

### Anywhere

| key                 | what it does                                  |
|---------------------|-----------------------------------------------|
| `<leader>jd` / `jc` | today's note / the calendar file              |
| `<leader>ca`        | the calendar as a month grid                  |
| `<leader>to`        | pick a day and add an item to it              |
| `<leader>nf`        | find or make a note                           |
| `<leader>ni` / `nb` | insert a `[[link]]` / list links to this note |
| `<leader>nl` / `np` | save a web page / open a saved one            |
| `<leader>sk`        | today's scratch note                          |

### In a `.dgx` file

| key                 | what it does                                       |
|---------------------|----------------------------------------------------|
| `<leader>ot`        | cycle todo, wip, done; wip starts the item's timer |
| `<leader>on`        | new todo below the current item                    |
| `Return`            | open the link, URL or path under the cursor        |
| `Tab` / `Shift-Tab` | fold this bullet / fold or unfold the whole file   |
| `>` / `<` (visual)  | demote / promote bullets                           |
| `g[` / `g]`         | go to the day before / after                       |

Set `vim.g.dgx_autosave = false` to turn off automatic saving. If
[fzf-lua](https://github.com/ibhagwan/fzf-lua) is installed, the pickers use it.

## Files and syntax

By default everything lives under `~/dgx`:

```text
~/dgx/
  planner/
    calendar.dgx     items with dates
    rhythm.dgx       items added to each new day's note
    days/            one note per day
  notes/             standalone notes and [[links]]
  saved/             web pages saved with dgx save
  scratch/           scratch notes
```

### Calendar items

In `calendar.dgx`:

```text
* scheduled
** dentist @dec 19 15:00
** trip @dec 23 - @dec 26
** [todo] taxes due:jan 15
** gym @dec 19 +1w
```

- `+1w` repeats every week (`d`, `w`, `m`, `y`).
- `++1w` repeats but skips dates already past.
- `.+1w` counts from the day the item is done.
- `{25m}` on a todo sets its time budget.
- The `~k3f9` token at the end of a line links an item to its copy in a day
  note; leave it in place.

### Rhythm items

In `rhythm.dgx`, headings say when items are added: `daily`, `weekdays`,
`weekends`, `mon wed`, or `every 3` (days since last done). Put items under
them as `** [todo] stretch`.

## Optional: Syncthing

If the notes are in a [Syncthing](https://syncthing.net) folder, `dgx-core`
waits until Syncthing has caught up before writing. Otherwise that check is
skipped.

## Settings

| variable        | what it does                                              |
|-----------------|-----------------------------------------------------------|
| `DGX_ROOT`      | where the notes are (`~/dgx`)                             |
| `DGX_BELL`      | a sound file for `timer` (else the terminal's bell)       |
| `DGX_SYNC_HUB`  | the Syncthing device that's always on, if there is one    |
| `DGX_SYNC_WAIT` | seconds to wait for Syncthing to catch up (default 90)    |

## Development

```sh
cargo test
```

`tests/golden/cases` holds planner folders before and after an operation, and
`tests/web` holds web pages and the notes made from them.

## License

GPL-3.0. See [LICENSE](LICENSE).
