# Executed by macOS after administrator approval, under an exclusive lock.
# Only compile-time payloads and a fixed action are substituted by Pico.
set -eu
umask 077
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
cd /
label=com.qzj.pico.tun
tools=/Library/PrivilegedHelperTools
daemons=/Library/LaunchDaemons
helper=$tools/$label
plist=$daemons/$label.plist
job=system/$label

trusted() {
    [ ! -L "$1" ] && [ "$(stat -f %u "$1")" = 0 ] &&
        [ $((0$(stat -f %Lp "$1") & 022)) -eq 0 ]
}
for dir in "$tools" "$daemons"; do
    [ -d "$dir" ] || mkdir -m 755 "$dir"
    trusted "$dir" || exit 1
done
for file in "$helper" "$plist"; do
    [ ! -L "$file" ] || exit 1
    if [ -e "$file" ]; then
        [ -f "$file" ] && trusted "$file" || exit 1
    fi
done
if [ -f "$plist" ] && plutil -lint "$plist" >/dev/null 2>&1; then
    [ "$(plutil -extract Label raw "$plist")" = "$label" ]
    [ "$(plutil -extract ProgramArguments.0 raw "$plist")" = "$helper" ]
fi

stage=$(mktemp -d "$tools/.$label.XXXXXX")
stopped=no
published=no
complete=no
finish() {
    if [ "$complete" = no ]; then
        if [ "$published" = yes ]; then
            rm -f "$helper" "$plist"
        fi
        if [ -f "$stage/old-helper" ]; then mv "$stage/old-helper" "$helper"; fi
        if [ -f "$stage/old.plist" ]; then mv "$stage/old.plist" "$plist"; fi
        # The transaction already failed. A failed restart must not skip cleanup.
        if [ "$stopped" = yes ] && [ -f "$plist" ]; then /bin/launchctl bootstrap system "$plist" || :; fi
    fi
    rm -f "$stage/new-helper" "$stage/new.plist" "$stage/old-helper" "$stage/old.plist"
    rmdir "$stage"
}
trap finish EXIT
trap 'exit 1' HUP INT TERM
if [ '@ACTION@' = install ]; then
    printf '%s' '@HELPER@' | base64 -D > "$stage/new-helper"
    printf '%s' '@PLIST@' | base64 -D > "$stage/new.plist"
    cd "$stage"
    printf '%s  new-helper\n%s  new.plist\n' '@HELPER_SHA@' '@PLIST_SHA@' | shasum -a 256 -c - >/dev/null
    plutil -lint new.plist >/dev/null
    chown root:wheel new-helper new.plist
    chmod 755 new-helper
    chmod 644 new.plist
    codesign --verify --strict new-helper
    cd /
fi
if /bin/launchctl print "$job" >/dev/null 2>&1; then
    /bin/launchctl bootout "$job"
    if [ -f "$plist" ]; then stopped=yes; fi
fi
if [ -f "$helper" ]; then mv "$helper" "$stage/old-helper"; fi
if [ -f "$plist" ]; then mv "$plist" "$stage/old.plist"; fi
if [ '@ACTION@' = install ]; then
    published=yes
    mv "$stage/new-helper" "$helper"
    mv "$stage/new.plist" "$plist"
    /bin/launchctl enable "$job"
    /bin/launchctl bootstrap system "$plist"
fi
complete=yes
