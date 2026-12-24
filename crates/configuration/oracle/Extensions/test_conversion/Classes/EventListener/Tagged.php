<?php

declare(strict_types=1);

namespace TYPO3Tests\TestConversion\EventListener;

use TYPO3\CMS\Core\Authentication\Event\AfterGroupsResolvedEvent;
use TYPO3\CMS\Core\Mail\Event\AfterMailerSentMessageEvent;
use TYPO3\CMS\Core\Resource\Event\ModifyFileDumpEvent;

final class Tagged
{
    public function groups(AfterGroupsResolvedEvent $event): void {}

    public function typed(AfterMailerSentMessageEvent $event): void {}

    public function dump(ModifyFileDumpEvent $event): void {}
}
