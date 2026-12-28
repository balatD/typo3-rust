<?php

$information = static fn(string $renderType, array $options = []): array => ['oracle' => ['renderType' => $renderType, 'options' => $options]];

return [
    'ctrl' => [
        'title' => 'Nodes',
        'label' => 'title',
        'crdate' => 'crdate',
        'type' => 'kind',
        'security' => ['ignorePageTypeRestriction' => true],
    ],
    'columns' => [
        'kind' => ['label' => 'Kind', 'config' => ['type' => 'input']],
        'title' => ['label' => 'Title', 'config' => ['type' => 'input', 'required' => true, 'size' => 20, 'max' => 40, 'fieldInformation' => $information('rustOracleInformation', ['text' => 'A <b>'])]],
        'day' => ['label' => 'Day', 'config' => ['type' => 'datetime', 'format' => 'date']],
        'summary' => ['label' => 'Summary <b>', 'description' => 'What it says', 'config' => [
            'type' => 'user',
            'renderType' => 'rustOracleSummary',
            'size' => 10,
            'items' => [],
            'fieldInformation' => $information('rustOracleInformation', ['text' => 'own']),
            'fieldControl' => ['resetSelection' => ['renderType' => 'resetSelection']],
            'fieldWizard' => ['oracle' => ['renderType' => 'rustOracleInformation', 'options' => ['text' => 'no options here']]],
        ]],
        'nothing' => ['label' => 'Nothing', 'config' => ['type' => 'user', 'renderType' => 'rustOracleEmpty']],
        'tint' => ['label' => 'Tint', 'config' => ['type' => 'color']],
        'forbidden' => ['label' => 'Forbidden', 'config' => ['type' => 'input', 'fieldInformation' => $information('rustOracleForbidden')]],
        'unknown' => ['label' => 'Unknown', 'config' => ['type' => 'user', 'renderType' => 'rustOracleUnknown']],
    ],
    'types' => [
        '0' => ['showitem' => 'title,day,summary,nothing,tint,unknown'],
        '1' => ['showitem' => 'title,forbidden'],
    ],
];
