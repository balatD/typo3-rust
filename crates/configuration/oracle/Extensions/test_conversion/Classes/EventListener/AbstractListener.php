<?php

declare(strict_types=1);

namespace TYPO3Tests\TestConversion\EventListener;

use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Extbase\Event\Mvc\BeforeActionCallEvent;

#[AsEventListener]
abstract class AbstractListener
{
    public function __invoke(BeforeActionCallEvent $event): void {}
}
