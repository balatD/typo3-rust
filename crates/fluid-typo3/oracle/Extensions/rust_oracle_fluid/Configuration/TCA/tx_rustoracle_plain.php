<?php

return [
    'ctrl' => [
        'title' => 'Plain',
        'label' => 'title',
        'iconfile' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/item.svg',
        'enablecolumns' => [
            'disabled' => 'hidden',
        ],
    ],
    'columns' => [
        'title' => ['config' => ['type' => 'input']],
    ],
    'types' => [
        '0' => ['showitem' => 'title'],
    ],
];
