<?php

declare(strict_types=1);

use TYPO3\CMS\Core\Information\Typo3Version;

defined('TYPO3') or die();

$GLOBALS['TYPO3_CONF_VARS']['RTE']['Presets']['site_package'] = 'EXT:site_package/Configuration/RTE/Default.yaml';
if ((new Typo3Version())->getMajorVersion() >= 13) {
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['site_package']['isNew'] = true;
}
