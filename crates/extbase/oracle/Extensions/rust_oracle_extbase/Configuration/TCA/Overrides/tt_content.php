<?php

declare(strict_types=1);

use TYPO3\CMS\Extbase\Utility\ExtensionUtility;

defined('TYPO3') or die();

ExtensionUtility::registerPlugin('RustOracleExtbase', 'Main', 'Main plugin');
ExtensionUtility::registerPlugin('RustOracleExtbase', 'Second', 'Second plugin');
