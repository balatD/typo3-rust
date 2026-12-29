#!/bin/sh
# Adds a sitepackage, georgringer/news and b13/container with content to a project of rustImportProjects.sh.
set -eu
export COMPOSER_NO_AUDIT=1 COMPOSER_NO_SECURITY_BLOCKING=1
mkdir -p packages
cp -R /seed/site_package packages/
composer config repositories.packages path 'packages/*'
composer require --no-interaction --no-progress georgringer/news b13/container acme/site-package:@dev
sed -i 's#^dependencies:#dependencies:\n  - acme/site-package\n  - georgringer/news#' config/sites/main/config.yaml
vendor/bin/typo3 extension:setup
php /seed/extensions.php
vendor/bin/typo3 cache:flush
