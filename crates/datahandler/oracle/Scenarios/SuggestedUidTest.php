<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\DataHandler\Scenarios;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Authentication\BackendUserAuthentication;
use TYPO3\CMS\Core\DataHandling\DataHandler;
use TYPO3\CMS\Core\Localization\LanguageServiceFactory;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records with a uid the caller gives ($suggestedInsertUids), which no upstream scenario
 * uses: the record gets it, and the next record without one comes behind it. On PostgreSQL
 * that needs DataHandler::postProcessDatabaseInsert().
 */
final class SuggestedUidTest extends FunctionalTestCase
{
    private const FIXTURES = __DIR__ . '/../../../../typo3/sysext/core/Tests/Functional/';

    private BackendUserAuthentication $backendUser;

    protected function setUp(): void
    {
        parent::setUp();
        $this->importCSVDataSet(self::FIXTURES . 'Fixtures/be_users_admin.csv');
        $this->importCSVDataSet(self::FIXTURES . 'Fixtures/pages.csv');
        $this->backendUser = $this->setUpBackendUser(1);
        $GLOBALS['LANG'] = $this->get(LanguageServiceFactory::class)->createFromUserPreferences($this->backendUser);
    }

    #[Test]
    public function nextRecordComesBehindGivenUid(): void
    {
        $this->create(['pid' => 1, 'header' => 'given', 'uid' => 40], ['tt_content:40' => true]);
        $this->create(['pid' => 1, 'header' => 'next'], []);
    }

    #[Test]
    public function givenUidBelowTheCounterLeavesItWhereItIs(): void
    {
        $this->create(['pid' => 1, 'header' => 'first'], []);
        $this->create(['pid' => 1, 'header' => 'second'], []);
        $this->create(['pid' => 1, 'header' => 'given again', 'uid' => 1], ['tt_content:1' => 'DELETE']);
        $this->create(['pid' => 1, 'header' => 'next'], []);
    }

    #[Test]
    public function uidWithoutSuggestionIsNotTaken(): void
    {
        $this->create(['pid' => 1, 'header' => 'not given', 'uid' => 40], []);
    }

    private function create(array $fields, array $suggested): void
    {
        $dataHandler = $this->get(DataHandler::class);
        $dataHandler->suggestedInsertUids = $suggested;
        $dataHandler->start(['tt_content' => ['NEW1' => $fields]], [], $this->backendUser);
        $dataHandler->process_datamap();
    }
}
