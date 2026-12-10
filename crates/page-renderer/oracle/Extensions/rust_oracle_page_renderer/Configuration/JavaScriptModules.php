<?php

return [
    'dependencies' => [],
    'tags' => ['oracle'],
    'imports' => [
        '@oracle/main.js' => 'EXT:rust_oracle_page_renderer/Resources/Public/JavaScript/main.js',
        '@oracle/app/' => [
            'path' => 'EXT:rust_oracle_page_renderer/Resources/Public/JavaScript/Modules/',
            'exclude' => [
                'EXT:rust_oracle_page_renderer/Resources/Public/JavaScript/Modules/Excluded/',
            ],
        ],
        '@oracle/plain/' => 'EXT:rust_oracle_page_renderer/Resources/Public/JavaScript/Modules/Nested/',
        '@oracle/missing/' => 'EXT:rust_oracle_page_renderer/Resources/Public/JavaScript/Missing/',
        '@oracle/virtual/' => 'VIRTUAL:oracle/',
        'oracle-bare' => 'EXT:rust_oracle_page_renderer/Resources/Public/JavaScript/main.js',
        'shared' => 'EXT:rust_oracle_page_renderer/Resources/Public/JavaScript/main.js',
    ],
];
