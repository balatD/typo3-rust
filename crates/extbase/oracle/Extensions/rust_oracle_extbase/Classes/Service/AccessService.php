<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleExtbase\Service;

use TYPO3\CMS\Core\Context\Context;

final readonly class AccessService
{
    public function __construct(private Context $context) {}

    public function isAllowed(): bool
    {
        return $this->context->getPropertyFromAspect('frontend.user', 'username') === 'member';
    }
}
