<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleFelogin\EventListener;

use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Mail\Event\AfterMailerSentMessageEvent;
use TYPO3\CMS\Core\Mail\Event\BeforeMailerSentMessageEvent;
use TYPO3\CMS\Core\PasswordPolicy\Event\EnrichPasswordValidationContextDataEvent;
use TYPO3\CMS\FrontendLogin\Event\BeforeRedirectEvent;
use TYPO3\CMS\FrontendLogin\Event\LoginConfirmedEvent;
use TYPO3\CMS\FrontendLogin\Event\LoginErrorOccurredEvent;
use TYPO3\CMS\FrontendLogin\Event\LogoutConfirmedEvent;
use TYPO3\CMS\FrontendLogin\Event\ModifyLoginFormViewEvent;
use TYPO3\CMS\FrontendLogin\Event\ModifyRedirectUrlValidationResultEvent;
use TYPO3\CMS\FrontendLogin\Event\PasswordChangeEvent;
use TYPO3\CMS\FrontendLogin\Event\SendRecoveryEmailEvent;

/**
 * Writes the events of EXT:felogin to a table and replaces what a listener may replace, while
 * EXTCONF/rust_oracle_felogin is set: "record", "modify" or "cancel".
 */
final readonly class EventRecorder
{
    public function __construct(private ConnectionPool $connectionPool) {}

    private function record(object $event, mixed ...$detail): string
    {
        $mode = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['rust_oracle_felogin'] ?? '';
        if ($mode !== '') {
            $this->connectionPool->getConnectionForTable('tx_rustoraclefelogin_event')->insert(
                'tx_rustoraclefelogin_event',
                [
                    'name' => substr(strrchr($event::class, '\\'), 1),
                    'detail' => json_encode($detail, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE),
                ]
            );
        }
        return $mode;
    }

    #[AsEventListener]
    public function redirect(BeforeRedirectEvent $event): void
    {
        $mode = $this->record($event, $event->getLoginType(), $event->getRedirectUrl(), $event->getRequest()->getControllerActionName());
        if ($mode === 'modify') {
            $event->setRedirectUrl('/public?listener=1');
        } elseif ($mode === 'cancel') {
            $event->setRedirectUrl('');
        }
    }

    #[AsEventListener]
    public function loginConfirmed(LoginConfirmedEvent $event): void
    {
        if ($this->record($event, $event->getRequest()->getControllerActionName()) === 'modify') {
            $event->getView()->assign('settings', ['success_header' => 'From the listener']);
        }
    }

    #[AsEventListener]
    public function loginError(LoginErrorOccurredEvent $event): void
    {
        $this->record($event, $event->getRequest()->getControllerActionName());
    }

    #[AsEventListener]
    public function logoutConfirmed(LogoutConfirmedEvent $event): void
    {
        if ($this->record($event, $event->getRequest()->getControllerActionName()) === 'modify') {
            $event->getView()->assign('settings', ['logout_message' => 'Bye']);
        }
    }

    #[AsEventListener]
    public function loginForm(ModifyLoginFormViewEvent $event): void
    {
        if ($this->record($event, $event->getRequest()->getControllerActionName()) === 'modify') {
            $event->getView()->assign('settings', ['showForgotPassword' => 1, 'welcome_header' => 'From the listener']);
        }
    }

    #[AsEventListener]
    public function redirectUrl(ModifyRedirectUrlValidationResultEvent $event): void
    {
        $mode = $this->record($event, $event->getRedirectUrl(), $event->getValidationResult());
        if ($mode === 'modify') {
            $event->setValidationResult($event->getRedirectUrl() === 'https://allowed.example/');
        }
    }

    #[AsEventListener]
    public function passwordChange(PasswordChangeEvent $event): void
    {
        $this->record($event, $event->getUser()['username'], $event->getHashedPassword(), $event->getRawPassword(), $event->getRequest()->getControllerActionName());
    }

    #[AsEventListener]
    public function policy(EnrichPasswordValidationContextDataEvent $event): void
    {
        $data = $event->getContextData();
        $this->record(
            $event,
            $event->getInitiatingClass(),
            $event->getUserData()['username'],
            $data->getLoginMode(),
            $data->getCurrentPasswordHash(),
            $data->getData('currentUsername'),
            $data->getData('currentFirstname'),
            $data->getData('currentLastname'),
        );
    }

    #[AsEventListener]
    public function recoveryMail(SendRecoveryEmailEvent $event): void
    {
        $email = $event->getEmail();
        $mode = $this->record($event, $event->getUserInformation()['username'], isset($event->getUserInformation()['password']), $email->getSubject(), $email->getTo()[0]->toString());
        if ($mode === 'modify') {
            $email->subject('From the lïstener')->assign('receiverName', 'Listener')->replyTo('reply@example.com');
        }
    }

    #[AsEventListener]
    public function beforeMail(BeforeMailerSentMessageEvent $event): void
    {
        $this->record($event, $event->getMessage()->getSubject());
    }

    #[AsEventListener]
    public function afterMail(AfterMailerSentMessageEvent $event): void
    {
        $this->record($event);
    }
}
