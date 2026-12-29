<?php

declare(strict_types=1);

/*
 * Records the policies of the system extensions and of Extensions/test_reader, with their sources as
 * ModelService writes them.
 *
 * Usage: PHP_IMAGE=ghcr.io/typo3/core-testing-php82:1.15 Build/Scripts/rustOracle.sh configuration policies
 */

use TYPO3\CMS\Core\Security\ContentSecurityPolicy\ModelService;

$root = dirname(__DIR__, 3);
require $root . '/vendor/autoload.php';
$service = new ModelService();
$result = [];
foreach ([...glob($root . '/typo3/sysext/*/Configuration/ContentSecurityPolicies.php'), __DIR__ . '/Extensions/test_reader/Configuration/ContentSecurityPolicies.php'] as $file) {
    $scopes = [];
    foreach (require $file as $scope => $collection) {
        $scopes[(string)$scope] = ['mutations' => array_map(static fn($mutation): array => [
            'mode' => $mutation->mode->value,
            'directive' => $mutation->directive->value,
            'sources' => $service->serializeSources(...$mutation->sources),
        ], $collection->mutations)];
    }
    $result[basename(dirname($file, 2))] = $scopes;
}
file_put_contents($argv[1], json_encode($result, JSON_THROW_ON_ERROR | JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES) . "\n");
