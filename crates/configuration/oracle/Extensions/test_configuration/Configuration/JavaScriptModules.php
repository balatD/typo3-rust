<?php

return [
    'dependencies' => ['core', 'backend'],
    'tags' => ['backend.module'],
    'imports' => [
        '@test/lib/' => ['path' => 'EXT:test_configuration/Resources/Public/JavaScript/', 'exclude' => ['EXT:test_configuration/Resources/Public/JavaScript/Excluded/']],
        '@test/virtual' => 'VIRTUAL:test',
        '@test/file.js' => 'EXT:test_configuration/Resources/Public/JavaScript/a.js',
        '@test/missing/' => 'EXT:test_configuration/Resources/Public/Missing/',
        '@test/lib/lib/one.js' => 'EXT:test_configuration/Resources/Public/JavaScript/a.js',
    ],
];
