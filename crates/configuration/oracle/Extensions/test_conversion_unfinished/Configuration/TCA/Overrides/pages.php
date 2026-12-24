<?php

use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;

$GLOBALS['TCA']['pages']['ctrl']['label_alt'] = 'subtitle';
$types = $GLOBALS['TCA']['pages']['types'];
$GLOBALS['TCA']['pages']['types'][1]['showitem'] = 'title';
$GLOBALS['TCA']['pages']['copy'] = $types;
$GLOBALS['TCA']['pages']['now'] = date('Y');
$GLOBALS['TCA']['pages']['columns'] += ['x' => []];
foreach ($GLOBALS['TCA'] as $table => $_) {
    unset($GLOBALS['TCA'][$table]['ctrl']['x']);
}
foreach (['a', 'b'] as $key) {
    if ($key === 'a') {
        continue;
    }
    $GLOBALS['TCA']['pages'][$key] = 1;
}
if (ExtensionManagementUtility::isLoaded('missing_extension')) {
    $value = 'other';
    \Vendor\Missing::call();
    return;
}
$GLOBALS['TCA']['pages']['value'] = $value;
$GLOBALS['TCA']['pages']['class'] = \Vendor\Missing::NAME;
$GLOBALS['TYPO3_CONF_VARS']['SYS']['sitename'] = 'no effect here';
$GLOBALS['TCA'] = [];
ExtensionManagementUtility::addTypoScriptSetup('no effect here');
ExtensionManagementUtility::addPiFlexFormValue('', 'x', 'y');
$columns = &$GLOBALS['TCA']['pages']['columns'];
$columns['z'] = 1;
ExtensionManagementUtility::addTCAcolumns('pages', ['old' => ['label' => 'Old', 'config' => ['type' => 'input', 'eval' => 'int']]]);
$state = 'a';
if (ExtensionManagementUtility::isLoaded('missing_extension')) {
    $state = 'b';
}
$GLOBALS['TCA']['pages']['state'] = $state;
$types = $GLOBALS['TCA']['pages']['types'];
unset($GLOBALS['TCA']['pages']['types'][1]);
$GLOBALS['TCA']['pages']['copy'] = $types;
