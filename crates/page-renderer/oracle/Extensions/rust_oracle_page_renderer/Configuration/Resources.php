<?php

declare(strict_types=1);

use TYPO3\CMS\Core\Package\Package;
use TYPO3\CMS\Core\Package\Resource\Definition\PublicFileDefinition;
use TYPO3\CMS\Core\Package\Resource\Definition\PublicResourceDefinition;
use TYPO3\CMS\Core\Package\Resource\Definition\ResourceDefinition;

return static function (Package $package) {
    return [
        new PublicResourceDefinition(
            relativePath: 'Resources/Assets',
            publicPrefix: 'oracle-assets',
        ),
        new PublicFileDefinition(
            relativePath: 'Resources/Single/single.css',
        ),
        new ResourceDefinition('Configuration'),
    ];
};
