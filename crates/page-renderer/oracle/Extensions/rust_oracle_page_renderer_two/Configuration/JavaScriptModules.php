<?php

return [
    'dependencies' => ['rust_oracle_page_renderer'],
    'imports' => [
        '@oracle-two/entry.js' => 'EXT:rust_oracle_page_renderer_two/Resources/Public/JavaScript/entry.js',
        'shared' => 'EXT:rust_oracle_page_renderer_two/Resources/Public/JavaScript/entry.js',
        '@oracle/app/override.js' => 'EXT:rust_oracle_page_renderer_two/Resources/Public/JavaScript/entry.js',
    ],
];
