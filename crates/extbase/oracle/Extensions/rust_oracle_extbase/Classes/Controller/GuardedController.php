<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleExtbase\Controller;

use Psr\Http\Message\ResponseInterface;
use TYPO3\CMS\Extbase\Attribute\Authorize;
use TYPO3\CMS\Extbase\Attribute\RateLimit;
use TYPO3\CMS\Extbase\Mvc\Controller\ActionController;
use TYPO3\CMS\RustOracleExtbase\Service\AccessService;

class GuardedController extends ActionController
{
    public function openAction(): ResponseInterface
    {
        return $this->allowed();
    }

    #[Authorize(requireLogin: true)]
    public function loginAction(): ResponseInterface
    {
        return $this->allowed();
    }

    #[Authorize(requireGroups: [2])]
    public function groupAction(): ResponseInterface
    {
        return $this->allowed();
    }

    #[Authorize(requireGroups: ['Premium'])]
    public function groupNameAction(): ResponseInterface
    {
        return $this->allowed();
    }

    #[Authorize(requireGroups: [99, 'Nobody', '1'])]
    public function groupsAction(): ResponseInterface
    {
        return $this->allowed();
    }

    #[Authorize(callback: 'mayPass')]
    public function callbackAction(): ResponseInterface
    {
        return $this->allowed();
    }

    #[Authorize(callback: [AccessService::class, 'isAllowed'])]
    public function serviceAction(): ResponseInterface
    {
        return $this->allowed();
    }

    #[Authorize(requireLogin: true)]
    #[Authorize(requireGroups: [1], callback: 'mayPass')]
    public function severalAction(): ResponseInterface
    {
        return $this->allowed();
    }

    #[RateLimit(limit: 2, interval: '10 minutes')]
    public function limitedAction(): ResponseInterface
    {
        return $this->allowed();
    }

    #[RateLimit(limit: 1, interval: '1 hour', message: 'limited')]
    #[Authorize(callback: 'mayPass')]
    public function limitedWithMessageAction(): ResponseInterface
    {
        return $this->allowed();
    }

    public function mayPass(): bool
    {
        return $this->request->hasArgument('pass') && $this->request->getArgument('pass') === 'yes';
    }

    private function allowed(): ResponseInterface
    {
        return $this->htmlResponse('<p>' . $this->request->getControllerActionName() . ' allowed</p>');
    }
}
