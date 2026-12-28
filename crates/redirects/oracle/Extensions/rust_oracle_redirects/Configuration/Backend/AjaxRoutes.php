<?php

return [
    'rust_oracle_command' => [
        'path' => '/rust-oracle/command',
        'methods' => ['POST'],
        'target' => \TYPO3\CMS\RustOracleRedirects\CommandController::class . '::run',
    ],
];
