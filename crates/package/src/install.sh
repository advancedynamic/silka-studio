#!/bin/sh
# Installs this application for the current user, or updates it. README.txt says
# how to remove it.
set -eu

id='@ID@'
name='@NAME@'
sizes='@SIZES@'

if [ $# -gt 0 ]; then
  printf 'Start ./install.sh without anything behind it.\n' >&2
  exit 2
fi

here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
bin=$HOME/.local/bin
home=$data/$id
program=$home/$id
entry=$data/applications/$id.desktop

# Copied beside the old file and then renamed, which also works while the
# application is open.
put() {
  cp "$1" "$2.new"
  chmod "$3" "$2.new"
  mv -f "$2.new" "$2"
}

mkdir -p "$home" "$bin" "$data/applications"
put "$here/app/$id" "$program" 755
put "$here/app/project.pack" "$home/project.pack" 644
# Something else with this name stays.
if [ ! -e "$bin/$id" ] || [ -L "$bin/$id" ]; then
  ln -sfn "$program" "$bin/$id"
fi
for size in $sizes; do
  folder=$data/icons/hicolor/${size}x$size/apps
  mkdir -p "$folder"
  put "$here/share/icons/hicolor/${size}x$size/apps/$id.png" "$folder/$id.png" 644
done

# The entry in the menu gets the full path, because ~/.local/bin is not searched
# on every system. In that path some characters need backslashes, and those need
# backslashes again.
quoted=$(printf '%s' "$program" |
  sed -e 's/\\/\\\\\\\\/g' -e 's/["`$]/\\\\&/g' -e 's/%/%%/g')
while IFS= read -r line; do
  case $line in
  Exec=*) printf 'Exec="%s"\n' "$quoted" ;;
  *) printf '%s\n' "$line" ;;
  esac
done <"$here/share/applications/$id.desktop" >"$entry.new"
mv -f "$entry.new" "$entry"

# Most systems notice the new entry by themselves; this makes it faster.
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q "$data/applications" 2>/dev/null || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t "$data/icons/hicolor" 2>/dev/null || true
fi

printf '%s is installed. You find it in your menu.\n' "$name"
if command -v ldd >/dev/null 2>&1; then
  missing=$(ldd "$program" 2>/dev/null |
    sed -n 's/^[[:space:]]*\([^ ]*\) => not found.*/  \1/p')
  if [ -n "$missing" ]; then
    printf '\nIt cannot start yet, because this system does not have:\n%s\n' "$missing"
    printf 'README.txt says how to install them.\n'
  fi
fi
