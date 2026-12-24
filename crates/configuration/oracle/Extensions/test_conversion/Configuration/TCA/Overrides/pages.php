<?php

use TYPO3\CMS\Core\Schema\Struct\SelectItem;
use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;
use TYPO3\CMS\Extbase\Utility\ExtensionUtility;
use TYPO3Tests\TestConversion\Settings;

defined('TYPO3') or die();

ExtensionManagementUtility::addTCAcolumns('pages', [
    'tx_testconversion_number' => ['label' => 'Number', 'config' => ['type' => 'number', 'size' => 10]],
]);
ExtensionManagementUtility::addToAllTCAtypes('pages', 'tx_testconversion_number', position: 'after:title');
$GLOBALS['TCA']['pages']['palettes']['title']['showitem'] .= ', --linebreak--, tx_testconversion_number';

ExtensionManagementUtility::registerPageTSConfigFile('test_conversion', 'Configuration/page.tsconfig', 'Test');

$types = $GLOBALS['TCA']['pages']['types']['1'];
$GLOBALS['TCA']['pages']['types'][116] = $types;
$GLOBALS['TCA']['pages']['types'][117] = $types;
$GLOBALS['TCA']['pages']['columns']['title']['label'] = ($GLOBALS['TCA'][Settings::TABLE]['ctrl']['title'] ?? '') ?: 'Fallback';

if (!isset($GLOBALS['TCA']['tt_content'])) {
    return;
}
$signature = ExtensionUtility::registerPlugin('TestConversion', 'List', 'List', group: null);
$GLOBALS['TCA']['tt_content']['types'][$signature]['columnsOverrides']['header']['label'] = 'Own';
ExtensionManagementUtility::addTcaSelectItem('tt_content', 'header_layout', new SelectItem('select', 'Own', 77, group: 'g'), '1', 'before');
ExtensionManagementUtility::addPlugin(['label' => 'Array', 'value' => 'test_array', 'icon' => 'x'], 'FILE:EXT:test_conversion/a.xml');
ExtensionManagementUtility::addPlugin(new SelectItem('select', 'Item', 'test_item'));
