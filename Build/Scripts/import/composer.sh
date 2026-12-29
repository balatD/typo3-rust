#!/bin/sh
# A project of the base distribution with the version of TYPO3 as the argument.
set -eu
# An advisory for the version of the port must not stop a test
export COMPOSER_NO_AUDIT=1 COMPOSER_NO_SECURITY_BLOCKING=1
composer create-project --no-install --no-interaction --remove-vcs "typo3/cms-base-distribution:^14.3" /tmp/project
cp -R /tmp/project/. /app/
cd /app
composer require --no-update --no-interaction typo3/cms-redirects:^14.3 typo3/cms-seo:^14.3 \
    typo3/cms-form:^14.3 typo3/cms-felogin:^14.3 typo3/cms-scheduler:^14.3 typo3/cms-styleguide:^14.3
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
' "$1"
composer install --no-interaction --no-progress
