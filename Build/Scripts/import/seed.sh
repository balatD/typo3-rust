#!/bin/sh
# Content for a project: seed.sh <name> <console of TYPO3>
set -eu
name="$1" typo3="$2"
if [ "$name" = classic ]; then
    for key in form felogin redirects seo scheduler; do php "$typo3" extension:activate "$key" >/dev/null 2>&1 || true; done
fi
php "$typo3" extension:setup
if [ "$name" = v13 ]; then
    php /seed/seed13.php
    exit
fi
# The archive of a release has no styleguide
[ "$name" = classic ] || php "$typo3" styleguide:generate --create -- all
php /seed/seed.php "$name"
php "$typo3" cache:flush
