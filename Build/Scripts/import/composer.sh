#!/bin/sh
# A project of the base distribution with the version of TYPO3 as the argument.
set -eu
# An advisory for the version of the port must not stop a test
export COMPOSER_NO_AUDIT=1 COMPOSER_NO_SECURITY_BLOCKING=1
case "$1" in 13.*) branch="^13.4" exact="^13.4" ;; *) branch="^14.3" exact="$1" ;; esac
composer create-project --no-install --no-interaction --remove-vcs "typo3/cms-base-distribution:$branch" /tmp/project
cp -R /tmp/project/. /app/
cd /app
composer require --no-update --no-interaction "typo3/cms-redirects:$branch" "typo3/cms-seo:$branch" \
    "typo3/cms-form:$branch" "typo3/cms-felogin:$branch" "typo3/cms-scheduler:$branch"
# All packages of TYPO3 in one version
php -r '
    $file = "composer.json";
    $composer = json_decode(file_get_contents($file), true);
    foreach ($composer["require"] as $name => $version) {
        if (str_starts_with($name, "typo3/cms-")) {
            $composer["require"][$name] = $argv[1];
        }
    }
    file_put_contents($file, json_encode($composer, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES));
' "$exact"
[ "$branch" = "^13.4" ] || composer require --no-update --no-interaction "typo3/cms-styleguide:$exact"
composer install --no-interaction --no-progress
