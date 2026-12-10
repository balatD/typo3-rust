<?php

return [
    'ctrl' => [
        'title' => 'Item',
        'label' => 'title',
        'typeicon_column' => 'kind',
        'typeicon_classes' => [
            'default' => 'rust-oracle-svg',
            'a' => 'rust-oracle-item-a',
            '2' => 'rust-oracle-bitmap',
            'a,b' => 'rust-oracle-sprite',
            'unregistered' => 'rust-oracle-not-registered',
            'mask' => 'rust-oracle-masked-###TYPE###',
        ],
        'delete' => 'deleted',
        'enablecolumns' => [
            'disabled' => 'hidden',
            'starttime' => 'starttime',
            'endtime' => 'endtime',
            'fe_group' => 'fe_group',
        ],
    ],
    'columns' => [
        'title' => ['config' => ['type' => 'input']],
        'kind' => ['config' => ['type' => 'input']],
    ],
    'types' => [
        '0' => ['showitem' => 'title, kind'],
    ],
];
