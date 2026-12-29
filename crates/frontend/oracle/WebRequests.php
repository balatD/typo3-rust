<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\ServerRequestInterface;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Frontend\Http\Application;

trait WebRequests
{
    /**
     * The tests run on the command line, where the address of a stored file gets its prefix twice.
     */
    protected function handle(Application $application, ServerRequestInterface $request): ResponseInterface
    {
        $initialize = static fn(bool $cli) => Environment::initialize(
            Environment::getContext(),
            $cli,
            Environment::isComposerMode(),
            Environment::getProjectPath(),
            Environment::getPublicPath(),
            Environment::getVarPath(),
            Environment::getConfigPath(),
            Environment::getCurrentScript(),
            Environment::isWindows() ? 'WINDOWS' : 'UNIX',
        );
        $initialize(false);
        try {
            return parent::handle($application, $request);
        } finally {
            $initialize(true);
        }
    }
}
