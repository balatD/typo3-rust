<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleFormfrontend\EventListener;

use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Frontend\Event\BeforePageCacheIdentifierIsHashedEvent;

/**
 * The cache identifiers do not depend on where the test instance is.
 */
final class PageCacheIdentifier
{
    #[AsEventListener]
    public function __invoke(BeforePageCacheIdentifierIsHashedEvent $event): void
    {
        $event->setPageCacheIdentifierParameters(['projectPath' => '/instance'] + $event->getPageCacheIdentifierParameters());
    }
}
