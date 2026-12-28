<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleFormfrontend\EventListener;

use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Form\Domain\Model\FormElements\FormElementInterface;
use TYPO3\CMS\Form\Event\AfterCurrentPageIsResolvedEvent;
use TYPO3\CMS\Form\Event\AfterFormIsBuiltEvent;
use TYPO3\CMS\Form\Event\BeforeEmailFinisherInitializedEvent;
use TYPO3\CMS\Form\Event\BeforeRenderableIsAddedToFormEvent;
use TYPO3\CMS\Form\Event\BeforeRenderableIsRemovedFromFormEvent;
use TYPO3\CMS\Form\Event\BeforeRenderableIsRenderedEvent;
use TYPO3\CMS\Form\Event\BeforeRenderableIsValidatedEvent;

/**
 * Writes the events of EXT:form to a table and changes what a listener may change, while
 * EXTCONF/rust_oracle_formfrontend is set: "record", "modify" or "jump".
 */
final readonly class EventRecorder
{
    public function __construct(private ConnectionPool $connectionPool) {}

    private function record(object $event, mixed ...$detail): string
    {
        $mode = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['rust_oracle_formfrontend'] ?? '';
        if ($mode !== '') {
            $this->connectionPool->getConnectionForTable('tx_rustoracleformfrontend_event')->insert(
                'tx_rustoracleformfrontend_event',
                [
                    'name' => substr(strrchr($event::class, '\\'), 1),
                    'detail' => json_encode($detail, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE),
                ]
            );
        }
        return $mode;
    }

    #[AsEventListener]
    public function built(AfterFormIsBuiltEvent $event): void
    {
        if ($this->record($event, $event->form->getIdentifier(), count($event->form->getPages())) === 'modify') {
            $event->form->setRenderingOption('submitButtonLabel', 'From the listener');
        }
    }

    #[AsEventListener]
    public function added(BeforeRenderableIsAddedToFormEvent $event): void
    {
        $renderable = $event->renderable;
        if ($this->record($event, $renderable->getIdentifier(), $renderable->getType(), $renderable->getLabel()) === 'modify' && $renderable->getIdentifier() === 'two') {
            $renderable->setLabel('Label of the listener');
        }
    }

    #[AsEventListener]
    public function removed(BeforeRenderableIsRemovedFromFormEvent $event): void
    {
        if ($this->record($event, $event->renderable->getType()) === 'modify') {
            $event->preventRemoval = true;
        }
    }

    #[AsEventListener]
    public function page(AfterCurrentPageIsResolvedEvent $event): void
    {
        $mode = $this->record(
            $event,
            $event->currentPage?->getIdentifier(),
            $event->lastDisplayedPage?->getIdentifier(),
            $event->formRuntime->getIdentifier(),
            $event->request->getControllerActionName(),
        );
        if ($mode === 'jump' && $event->lastDisplayedPage !== null) {
            $event->currentPage = $event->lastDisplayedPage->getIndex() === 0
                ? $event->formRuntime->getFormDefinition()->getPageByIndex(2)
                : null;
        }
    }

    #[AsEventListener]
    public function validated(BeforeRenderableIsValidatedEvent $event): void
    {
        // The name of a honeypot is random.
        $identifier = $event->renderable->getType() === 'Honeypot' ? '' : $event->renderable->getIdentifier();
        if ($this->record($event, $identifier, $event->value, $event->formRuntime['one']) === 'modify' && $identifier === 'one') {
            $event->value .= ' and more';
        }
    }

    #[AsEventListener]
    public function mail(BeforeEmailFinisherInitializedEvent $event): void
    {
        $options = $event->getOptions();
        $context = $event->getFinisherContext();
        if ($this->record($event, $options['subject'], $context->getFormRuntime()->getIdentifier(), $context->getFormValues()['name']) === 'modify') {
            $event->setOptions(['subject' => 'Subject of the listener for {name}', 'addHtmlPart' => '0'] + $options);
        }
    }

    #[AsEventListener]
    public function rendered(BeforeRenderableIsRenderedEvent $event): void
    {
        $renderable = $event->renderable;
        $identifier = $renderable->getType() === 'Honeypot' ? '' : $renderable->getIdentifier();
        if ($this->record($event, $identifier, $event->formRuntime->getCurrentPage()?->getIdentifier(), count($event->formRuntime->getFormDefinition()->getElements())) === 'modify'
            && $renderable instanceof FormElementInterface
            && $identifier === 'two'
        ) {
            $renderable->setProperty('elementDescription', 'Description of the listener');
        }
    }
}
