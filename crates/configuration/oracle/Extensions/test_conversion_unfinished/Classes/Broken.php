<?php

namespace TYPO3Tests\TestConversionUnfinished;

use TYPO3\CMS\Core\Attribute\AsEventListener;

final class Broken
{
    #[AsEventListener]
    public function untyped($event): void {}

    #[AsEventListener(event: \Vendor\Missing::EVENT)]
    public function unknown(object $event): void {}

    #[AsEventListener(event: 'Vendor\\OwnEvent')]
    public function own(object $event): void {}
}
