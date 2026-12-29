#!/bin/sh
# Installs everything: the commands (dgx, scratch, timer, dgx-core), the
# Neovim extension, and a starter planner when there's none.
#
#   ./install.sh           install, or update an earlier install
#   ./install.sh --force   also replace files this script didn't install
#
#   PREFIX     the commands go in $PREFIX/bin (default ~/.local)
#   DGX_ROOT   where the notes are (default ~/dgx)
set -eu
cd "$(dirname "$0")"

force=
case ${1-} in
  '') ;;
  --force) force=1 ;;
  *) sed -n '/^set -eu/q;2,$s/^# \{0,1\}//p' "$0"; exit 1 ;;
esac

fail() { echo "install.sh: $*" >&2; exit 1; }

data=${XDG_DATA_HOME:-$HOME/.local/share}
bin=${PREFIX:-$HOME/.local}/bin
plugin=$data/nvim/site/pack/dgx/start/dgx
config=${XDG_CONFIG_HOME:-$HOME/.config}/nvim
root=${DGX_ROOT:-$HOME/dgx}
installed=$data/dgx-core/installed # what earlier runs put in place
programs='dgx-core timer dgx scratch'

command -v cargo >/dev/null || fail "needs Rust 1.89 or later (https://rustup.rs)"
command -v nvim >/dev/null || fail "needs Neovim 0.10 or later"
nvim --headless -u NONE -c "if !has('nvim-0.10') | cquit | endif" -c quit 2>/dev/null ||
  fail "needs Neovim 0.10 or later"
command -v curl >/dev/null || echo "note: without curl, dgx save and the Syncthing check don't work" >&2

# nothing is replaced that an earlier run didn't put there
ours() { [ -f "$installed" ] && grep -Fqx -- "$1" "$installed"; }
if [ -z "$force" ]; then
  taken=
  set -- "$plugin"
  for p in $programs; do set -- "$@" "$bin/$p"; done
  for path in "$@"; do
    if [ -e "$path" ] || [ -L "$path" ]; then
      ours "$path" || taken="$taken
  $path"
    fi
  done
  if [ -e "$config/lua/dgx" ] || [ -L "$config/lua/dgx" ]; then
    taken="$taken
  $config/lua/dgx (it would be loaded instead of this extension)"
  fi
  [ -z "$taken" ] || fail "nothing installed, these are already there:$taken
Move them away, or use --force to replace them."
fi

cargo build --release --locked
target=${CARGO_TARGET_DIR:-target}

# put in place by renaming, so a link there is replaced, not written through
mkdir -p "$bin"
for p in $programs; do
  case $p in
    dgx-core|timer) from=$target/release/$p ;;
    *) from=bin/$p ;;
  esac
  cp "$from" "$bin/.$p.new"
  chmod 755 "$bin/.$p.new"
  mv -f "$bin/.$p.new" "$bin/$p"
done

mkdir -p "$(dirname "$plugin")"
rm -rf "$plugin"
cp -R nvim "$plugin"

mkdir -p "$(dirname "$installed")"
{ echo "$plugin"; for p in $programs; do echo "$bin/$p"; done; } >"$installed"

mkdir -p "$root/planner/days" "$root/notes"
if [ ! -e "$root/planner/calendar.dgx" ]; then
  printf 'calendar\n* scheduled\n' >"$root/planner/calendar.dgx"
fi
if [ ! -e "$root/planner/rhythm.dgx" ]; then
  cat >"$root/planner/rhythm.dgx" <<'EOF'
rhythm: items added to each day's note
* daily
* weekdays
* sat sun
* every 3
EOF
fi

echo "Installed: $programs, in $bin"
echo "           $plugin"
echo "Notes are in $root. Start with: dgx"
case :$PATH: in *":$bin:"*) ;; *) echo "Add $bin to your PATH." ;; esac
[ "$root" = "$HOME/dgx" ] || echo "Set DGX_ROOT=$root in your shell's profile."
