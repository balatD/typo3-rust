<?php

$GLOBALS['SiteConfiguration']['site']['columns'] += [
    'oracleCheck' => ['label' => 'Check', 'config' => ['type' => 'check']],
    'oracleSelect' => ['label' => 'Select', 'config' => ['type' => 'select', 'renderType' => 'selectSingle', 'items' => [
        ['label' => 'None', 'value' => 0],
        ['label' => 'One', 'value' => 1],
        ['label' => 'Text', 'value' => 'text'],
    ]]],
    'oracleNumber' => ['label' => 'Number', 'config' => ['type' => 'number', 'range' => ['lower' => 2, 'upper' => 8]]],
    'oracleInt' => ['label' => 'Int', 'config' => ['type' => 'input', 'eval' => 'int']],
    'oracleText' => ['label' => 'Text', 'description' => 'Any text', 'config' => ['type' => 'text', 'rows' => 3]],
    'oracleEval' => ['label' => 'Not implemented', 'config' => ['type' => 'input', 'eval' => 'trim,unique']],
    'oracleGroup' => ['label' => 'Not implemented either', 'config' => ['type' => 'group', 'allowed' => 'pages']],
];
$GLOBALS['SiteConfiguration']['site']['types']['0']['showitem'] .= ', --div--;Oracle, oracleCheck, oracleSelect, oracleNumber, oracleInt, oracleText';
