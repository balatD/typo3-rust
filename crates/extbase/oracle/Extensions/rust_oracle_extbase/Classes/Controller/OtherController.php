<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleExtbase\Controller;

use Psr\Http\Message\ResponseInterface;
use TYPO3\CMS\Extbase\Mvc\Controller\ActionController;

class OtherController extends ActionController
{
    public function indexAction(): ResponseInterface
    {
        return $this->htmlResponse();
    }

    public function infoAction(): ResponseInterface
    {
        return $this->htmlResponse('<p>' . htmlspecialchars(
            $this->request->getPluginName() . '/' . $this->request->getControllerName() . '/'
            . json_encode($this->request->getArguments()) . '/' . json_encode($this->settings)
        ) . '</p>');
    }

    public function secondAction(): ResponseInterface
    {
        return $this->htmlResponse('<p>second</p>');
    }

    /**
     * Registered for the plugin "Main", but not public knowledge.
     */
    public function guardedAction(): ResponseInterface
    {
        return $this->htmlResponse('<p>guarded</p>');
    }

    /**
     * Not registered for any plugin.
     */
    public function secretAction(): ResponseInterface
    {
        return $this->htmlResponse('<p>secret</p>');
    }
}
