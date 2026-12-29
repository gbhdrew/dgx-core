# dgx-core

A plain-text planner and notes, for the shell and Neovim, loosely based on
Emacs' org-mode. Each day has a note; items with a date live in a calendar
file and get a copy in that day's note, and changing either one changes the
other. A small Rust program does the planner work, with no dependencies.

## Install

Needs Rust 1.89+, Neovim 0.10+ and curl, on Linux or macOS.

    ./install.sh

This installs the commands to `~/.local/bin`, the Neovim extension as a package
(no config changes needed), and a starter planner in `~/dgx`. It won't replace
files it didn't install, unless run with `--force`. Set `PREFIX` or `DGX_ROOT`
to use other folders. Run it again to update.

## Commands

| command               | what it does                                        |
|-----------------------|-----------------------------------------------------|
| `dgx`                 | open today's note, made and filled in               |
| `dgx NAME`            | open the note NAME, made when new                   |
| `dgx f` / `dgx p`     | find a note / open a saved web page                 |
| `dgx cal`             | open the calendar file                              |
| `dgx list`            | today's open todos                                  |
| `dgx add [next] TEXT` | a todo in today's note (`next`: at the top)         |
| `dgx next [TEXT]`     | move a todo to the top                              |
| `dgx done [TEXT]`     | tick a todo; a repeating one moves to its next date |
| `dgx log TEXT`        | a timestamped line in today's log                   |
| `dgx save URL`        | save a web page's text as a note                    |
| `scratch`             | open today's scratch note                           |
| `timer [MIN] [LABEL]` | a countdown in the background; `timer status`, `timer cancel` |
| `dgx-core`            | the planner program the others use; run it without arguments for its commands |

## Neovim extension

It works on `.dgx` files: bullets, folding, highlighting, automatic saving, and a
calendar sync on every save. Press a prefix such as `<leader>n` and wait to see
its keys.

| key                     | what it does                                       |
|-------------------------|----------------------------------------------------|
| `<leader>jd` / `jc`     | today's note / the calendar file                   |
| `<leader>ca`            | the calendar as a month grid                       |
| `<leader>to`            | pick a day and add an item to it                   |
| `<leader>nf`            | find or make a note                                |
| `<leader>ni` / `nb`     | insert a `[[link]]` / list links to this note      |
| `<leader>nl` / `np`     | save a web page / open a saved one                 |
| `<leader>sk`            | today's scratch note                               |

In a `.dgx` file:

| key                     | what it does                                       |
|-------------------------|----------------------------------------------------|
| `<leader>ot`            | cycle todo, wip, done; wip starts the item's timer |
| `<leader>on`            | new todo below                                     |
| `Return`                | open the link, URL or path under the cursor        |
| `Tab` / `Shift-Tab`     | fold this bullet / the whole file                  |
| `>` / `<` (visual)      | demote / promote bullets                           |
| `g[` / `g]`             | the day before / after                             |

`vim.g.dgx_autosave = false` turns off automatic saving. With
[fzf-lua](https://github.com/ibhagwan/fzf-lua) installed, the pickers use it.

## The files

    ~/dgx/planner/calendar.dgx     items with dates
    ~/dgx/planner/rhythm.dgx       items added to each new day's note
    ~/dgx/planner/days/            a note per day
    ~/dgx/notes/  saved/  scratch/

In `calendar.dgx`:

    * scheduled
    ** dentist @dec 19 15:00
    ** trip @dec 23 - @dec 26
    ** [todo] taxes due:jan 15
    ** gym @dec 19 +1w

`+1w` repeats every week (`d`, `w`, `m`, `y`); `++1w` skips dates already past,
and `.+1w` counts from the day it's done. `{25m}` on a todo is its time budget.
The `~k3f9` at the end of a line links an item to its copy: leave it there.

In `rhythm.dgx`, headings say when: `daily`, `weekdays`, `weekends`, `mon wed`,
or `every 3` (days since last done). Items go under them as `** [todo] stretch`.

Preparing today's note also carries over unfinished items from the last week.

## Settings

| variable        | what it does                                              |
|-----------------|-----------------------------------------------------------|
| `DGX_ROOT`      | where the notes are (`~/dgx`)                             |
| `DGX_BELL`      | a sound file for `timer` (else the terminal's bell)       |
| `DGX_SYNC_HUB`  | the Syncthing device that's always on, if there is one    |
| `DGX_SYNC_WAIT` | seconds to wait for Syncthing to catch up (90)            |

If the notes are in a [Syncthing](https://syncthing.net) folder, `dgx-core`
waits until it has caught up before it writes. Otherwise that check is skipped.

## Development

    cargo test

`tests/golden/cases` holds planner folders before and after an operation,
and `tests/web` web pages and the notes made from them.

## License

GPL-3.0. See [LICENSE](LICENSE).
