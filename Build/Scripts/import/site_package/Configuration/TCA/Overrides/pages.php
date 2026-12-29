<?php

use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;

defined('TYPO3') or die();

ExtensionManagementUtility::registerPageTSConfigFile('site_package', 'Configuration/page.tsconfig', 'Site package');
$GLOBALS['TCA']['pages']['columns']['subtitle']['config']['max'] = 120;
