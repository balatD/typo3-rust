<?php

use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;
use TYPO3\CMS\Extbase\Utility\ExtensionUtility;

defined('TYPO3') or die();

if (!isset($GLOBALS['TCA']['tt_content'])) {
    return;
}
foreach (['List', 'Detail'] as $plugin) {
    $signature = ExtensionUtility::registerPlugin('TestReader', $plugin, $plugin);
    ExtensionManagementUtility::addPiFlexFormValue('*', 'FILE:EXT:test_reader/' . $plugin . '.xml', $signature);
}
ExtensionManagementUtility::addPiFlexFormValue('list', 'FILE:EXT:test_reader/ignored.xml');
ExtensionManagementUtility::addPiFlexFormValue('', '', 'testreader_list');
