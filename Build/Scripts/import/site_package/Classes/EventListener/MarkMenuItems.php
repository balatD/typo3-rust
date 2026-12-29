<?php

declare(strict_types=1);

namespace Acme\SitePackage\EventListener;

use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Frontend\Event\FilterMenuItemsEvent;

#[AsEventListener('acme/site-package/menu')]
final class MarkMenuItems
{
    public function __invoke(FilterMenuItemsEvent $event): void
    {
        $event->setFilteredMenuItems($event->getFilteredMenuItems());
    }
}
