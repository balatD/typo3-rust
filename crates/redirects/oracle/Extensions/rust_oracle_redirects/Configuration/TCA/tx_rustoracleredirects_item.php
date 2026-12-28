<?php

return [
    'ctrl' => [
        'title' => 'Item',
        'label' => 'title',
        'delete' => 'deleted',
        'enablecolumns' => ['disabled' => 'hidden'],
        'rootLevel' => -1,
    ],
    'columns' => [
        'title' => ['label' => 'Title', 'config' => ['type' => 'input']],
    ],
    'types' => ['1' => ['showitem' => 'title']],
];
