<?php

return [
    'ctrl' => [
        'title' => 'Typed without classes',
        'label' => 'title',
        'typeicon_column' => 'kind',
        'iconfile' => 'EXT:rust_oracle_fluid/Resources/Public/Icons/item.png',
    ],
    'columns' => [
        'title' => ['config' => ['type' => 'input']],
        'kind' => ['config' => ['type' => 'input']],
    ],
    'types' => [
        '0' => ['showitem' => 'title, kind'],
    ],
];
