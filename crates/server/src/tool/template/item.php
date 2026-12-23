<?php

return [
    'ctrl' => [
        'title' => 'LLL:EXT:__key__/Resources/Private/Language/locallang.xlf:item',
        'label' => 'title',
        'tstamp' => 'tstamp',
        'crdate' => 'crdate',
        'delete' => 'deleted',
        'sortby' => 'sorting',
        // Allows records on normal pages, not only in folders
        'security' => [
            'ignorePageTypeRestriction' => true,
        ],
        'enablecolumns' => [
            'disabled' => 'hidden',
        ],
        'typeicon_classes' => [
            'default' => 'mimetypes-x-content-text',
        ],
    ],
    'columns' => [
        'title' => [
            'label' => 'LLL:EXT:__key__/Resources/Private/Language/locallang.xlf:item.title',
            'config' => [
                'type' => 'input',
                'required' => true,
            ],
        ],
        'description' => [
            'label' => 'LLL:EXT:__key__/Resources/Private/Language/locallang.xlf:item.description',
            'config' => [
                'type' => 'text',
            ],
        ],
    ],
    'types' => [
        '0' => [
            'showitem' => 'title, description, hidden',
        ],
    ],
];
