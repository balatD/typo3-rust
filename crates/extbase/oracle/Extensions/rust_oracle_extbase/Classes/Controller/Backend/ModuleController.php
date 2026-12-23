<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleExtbase\Controller\Backend;

use Psr\Http\Message\ResponseInterface;
use TYPO3\CMS\Backend\Template\ModuleTemplateFactory;
use TYPO3\CMS\Core\Type\ContextualFeedbackSeverity;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Extbase\Attribute\Authorize;
use TYPO3\CMS\Extbase\Attribute\RateLimit;
use TYPO3\CMS\Extbase\Configuration\ConfigurationManagerInterface;
use TYPO3\CMS\Extbase\Http\ForwardResponse;
use TYPO3\CMS\Extbase\Mvc\Controller\ActionController;
use TYPO3Tests\ExtbaseUpload\Domain\Model\Singlefile;
use TYPO3Tests\ExtbaseUpload\Domain\Repository\SinglefileRepository;

class ModuleController extends ActionController
{
    public function __construct(private readonly ModuleTemplateFactory $moduleTemplateFactory) {}

    public function indexAction(): ResponseInterface
    {
        $moduleTemplate = $this->moduleTemplateFactory->create($this->request);
        $moduleTemplate->setTitle('Oracle', 'Index');
        $moduleTemplate->assignMultiple(['items' => ['a' => 'One', 'b' => '<Two>'], 'settings' => $this->settings]);
        return $moduleTemplate->renderResponse('Backend/Module/Index');
    }

    public function plainAction(): ResponseInterface
    {
        return $this->htmlResponse();
    }

    public function infoAction(): ResponseInterface
    {
        $framework = $this->configurationManager->getConfiguration(ConfigurationManagerInterface::CONFIGURATION_TYPE_FRAMEWORK);
        return $this->jsonResponse(json_encode([
            'extension' => $this->request->getControllerExtensionName(),
            'plugin' => $this->request->getPluginName(),
            'controller' => $this->request->getControllerName(),
            'action' => $this->request->getControllerActionName(),
            'format' => $this->request->getFormat(),
            'arguments' => array_diff_key($this->request->getArguments(), ['token' => 1]),
            'framework' => $framework,
        ], JSON_THROW_ON_ERROR));
    }

    public function urisAction(): ResponseInterface
    {
        $build = fn(\Closure $configure) => $configure($this->uriBuilder->reset());
        return $this->jsonResponse(json_encode([
            'plain' => $build(static fn($b) => $b->uriFor()),
            'action' => $build(static fn($b) => $b->uriFor('info', ['a' => 1, 'b' => ['c' => 'ä']])),
            'controller' => $build(static fn($b) => $b->uriFor('show', [], 'Second')),
            'unknown' => $build(static fn($b) => $b->uriFor('nowhere')),
            'other module' => $build(static fn($b) => $b->uriFor('show', [], 'Second', null, 'oracle_admin')),
            'absolute' => $build(static fn($b) => $b->setCreateAbsoluteUri(true)->setSection('top')->uriFor('info')),
            'query string' => $build(static fn($b) => $b->setAddQueryString(true)->uriFor('info')),
            'excluded' => $build(static fn($b) => $b->setAddQueryString(true)->setArgumentsToBeExcludedFromQueryString(['id', 'token'])->uriFor('info')),
            'format' => $build(static fn($b) => $b->setFormat('xml')->uriFor('info')),
            'route' => $build(static fn($b) => $b->setArguments(['route' => 'web_layout', 'id' => 2])->build()),
        ], JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES));
    }

    public function flashAction(): ResponseInterface
    {
        $this->addFlashMessage('Saved <b>', 'Title');
        $this->addFlashMessage('Never shown', '', ContextualFeedbackSeverity::ERROR, false);
        return $this->redirect('messages');
    }

    public function messagesAction(): ResponseInterface
    {
        $moduleTemplate = $this->moduleTemplateFactory->create($this->request);
        $moduleTemplate->setFlashMessageQueue($this->getFlashMessageQueue());
        $this->addFlashMessage('Now', '', ContextualFeedbackSeverity::WARNING, false);
        return $moduleTemplate->renderResponse('Backend/Module/Messages');
    }

    public function redirectAction(): ResponseInterface
    {
        return $this->redirect('show', 'Second', null, ['a' => 1]);
    }

    public function forwardAction(): ResponseInterface
    {
        return (new ForwardResponse('show'))->withControllerName('Second')->withArguments(['x' => 'forwarded']);
    }

    public function statusAction(): ResponseInterface
    {
        $this->throwStatus(410, 'Gone', 'Gone away');
    }

    public function failedAction(): ResponseInterface
    {
        return $this->htmlResponse('failed')->withStatus(409)->withHeader('X-Module', 'oracle');
    }

    public function jsonAction(): ResponseInterface
    {
        return $this->jsonResponse('{"json":true}');
    }

    #[Authorize(requireLogin: true)]
    public function guardedAction(): ResponseInterface
    {
        return $this->htmlResponse('guarded');
    }

    #[RateLimit(limit: 1, interval: '1 hour')]
    public function limitedAction(): ResponseInterface
    {
        return $this->htmlResponse('limited');
    }

    public function formAction(): ResponseInterface
    {
        return $this->htmlResponse();
    }

    public function newFileAction(): ResponseInterface
    {
        $this->view->assign('item', new Singlefile());
        return $this->htmlResponse();
    }

    public function createFileAction(Singlefile $item): ResponseInterface
    {
        $item->setPid(2);
        GeneralUtility::makeInstance(SinglefileRepository::class)->add($item);
        return $this->redirect('info');
    }

    public function exceptionAction(): ResponseInterface
    {
        throw new \DomainException('Failure of the module', 1766500001);
    }

    /**
     * Not registered for the module.
     */
    public function secretAction(): ResponseInterface
    {
        return $this->htmlResponse('secret');
    }
}
