<?php

return [
    'backend' => [
        'typo3/cms-backend/csp-report' => ['disabled' => true],
        'typo3/cms-backend/csp-headers' => ['disabled' => 1, 'target' => 'Vendor\\Test\\Headers'],
        'test/between' => ['target' => 'Vendor\\Test\\Between', 'after' => ['typo3/cms-backend/backend-routing', 'test/unknown'], 'before' => ['typo3/cms-backend/authentication']],
        'test/no-order' => ['target' => 'Vendor\\Test\\NoOrder'],
        // Replaces the first entry of the list
        'typo3/cms-backend/locked-backend' => ['after' => ['test/no-order']],
    ],
    'test' => [
        'test/b' => ['target' => 'Vendor\\Test\\B', 'after' => ['test/a']],
        'test/a' => ['target' => 'Vendor\\Test\\A'],
        'test/c' => ['target' => 'Vendor\\Test\\C', 'before' => ['test/a']],
    ],
];
