<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleListeners;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\DataHandling\DataHandler;
use TYPO3\CMS\Core\DataHandling\DataHandlerCheckModifyAccessListHookInterface;
use TYPO3\CMS\Core\Utility\GeneralUtility;

/**
 * Logs each call for two tables and refuses, replaces or changes what certain records ask for.
 */
final class DataHandlerHook implements DataHandlerCheckModifyAccessListHookInterface
{
    private function log(string $method, string $table, string $message = ''): void
    {
        if (in_array($table, ['', 'tt_content', 'sys_category'], true)) {
            GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionForTable('sys_log')
                ->insert('sys_log', ['details' => rtrim($method . ' ' . $table . ' ' . $message)]);
        }
    }

    /** An id without the random part */
    private static function id(int|string $id): string
    {
        return strlen((string)$id) > 10 ? 'NEW' : (string)$id;
    }

    private static function fields(array $fields): string
    {
        return implode(',', array_keys($fields));
    }

    public function processDatamap_beforeStart(DataHandler $dataHandler): void
    {
        $this->log('beforeStart', '', implode(',', array_keys($dataHandler->datamap)));
    }

    public function processDatamap_preProcessFieldArray(array|null &$incomingFieldArray, string $table, int|string $id, DataHandler $dataHandler): void
    {
        $header = $incomingFieldArray['header'] ?? '';
        $this->log('preProcessFieldArray', $table, self::id($id) . ' ' . $header);
        if ($header === 'broken') {
            throw new \RuntimeException('The hook failed', 1733400003);
        }
        if ($header === 'changed') {
            $incomingFieldArray['header'] = 'changed by the hook';
        }
        if ($header === 'skipped') {
            $incomingFieldArray = null;
        }
    }

    public function checkRecordUpdateAccess(string $table, int|string $id, array $data, ?bool $access, DataHandler $dataHandler): ?bool
    {
        $this->log('checkRecordUpdateAccess', $table, self::id($id));
        if ($table === 'tt_content') {
            return match ((int)$id) {
                200 => false,
                206 => true,
                default => $access,
            };
        }
        return $access;
    }

    public function processDatamap_postProcessFieldArray(string $status, string $table, int|string $id, array &$fieldArray, DataHandler $dataHandler): void
    {
        $this->log('postProcessFieldArray', $table, $status . ' ' . self::id($id) . ' ' . self::fields($fieldArray));
        if (($fieldArray['header'] ?? '') === 'completed') {
            $fieldArray['subheader'] = 'by the hook';
        }
    }

    public function processDatamap_afterDatabaseOperations(string $status, string $table, int|string $id, array $fieldArray, DataHandler $dataHandler): void
    {
        $uid = $dataHandler->substNEWwithIDs[$id] ?? 0;
        $this->log('afterDatabaseOperations', $table, $status . ' ' . self::id($id) . ' ' . $uid . ' ' . ($fieldArray['categories'] ?? '') . ' ' . ($fieldArray['assets'] ?? ''));
    }

    public function processDatamap_afterAllOperations(DataHandler $dataHandler): void
    {
        $this->log('afterAllOperations', '', (string)count($dataHandler->errorLog));
    }

    public function processCmdmap_beforeStart(DataHandler $dataHandler): void
    {
        $this->log('commands beforeStart', '', implode(',', array_keys($dataHandler->cmdmap)));
        // Nobody deletes this record
        unset($dataHandler->cmdmap['tt_content'][203]);
    }

    public function processCmdmap_preProcess(string $command, string $table, int|string $id, mixed $value, DataHandler $dataHandler, mixed $pasteUpdate): void
    {
        $this->log('preProcess', $table, $command . ' ' . $id . ' ' . (is_array($pasteUpdate) ? self::fields($pasteUpdate) : ''));
        if ((int)$id === 205) {
            throw new \RuntimeException('The hook failed', 1733400003);
        }
    }

    public function processCmdmap(string $command, string $table, int|string $id, mixed $value, bool &$commandIsProcessed, DataHandler $dataHandler, mixed $pasteUpdate): void
    {
        $this->log('process', $table, $command . ' ' . $id);
        if ((int)$id === 201 || $command === 'archive') {
            $commandIsProcessed = true;
        }
    }

    public function processCmdmap_deleteAction(string $table, int $id, array $recordToDelete, bool &$recordWasDeleted, DataHandler $dataHandler): void
    {
        $this->log('deleteAction', $table, $id . ' ' . ($recordToDelete['header'] ?? ''));
        if ($id === 202) {
            $recordWasDeleted = true;
        }
    }

    public function processCmdmap_postProcess(string $command, string $table, int|string $id, mixed $value, DataHandler $dataHandler, mixed $pasteUpdate, array &$pasteDatamap): void
    {
        $this->log('postProcess', $table, $command . ' ' . $id . ' ' . self::fields($dataHandler->copyMappingArray));
        $copy = $dataHandler->copyMappingArray['tt_content'][$id] ?? null;
        if ($copy !== null) {
            $pasteDatamap['tt_content'][$copy]['subheader'] = 'copied';
        }
    }

    public function processCmdmap_afterFinish(DataHandler $dataHandler): void
    {
        $this->log('afterFinish', '', (string)count($dataHandler->errorLog));
    }

    public function checkModifyAccessList(&$accessAllowed, $table, DataHandler $parent): void
    {
        $this->log('checkModifyAccessList', $table, (string)(int)$accessAllowed);
        if ($table === 'sys_category' && isset($parent->datamap['sys_category']['1'])) {
            $accessAllowed = false;
        }
        if ($table === 'backend_layout') {
            $accessAllowed = true;
        }
    }
}
