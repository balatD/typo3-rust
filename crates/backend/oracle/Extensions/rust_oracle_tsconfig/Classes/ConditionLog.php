<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleTsconfig;

use TYPO3\CMS\Core\Log\LogRecord;
use TYPO3\CMS\Core\Log\Writer\AbstractWriter;

/** Keeps what the conditions log, for the answer of the same request */
final class ConditionLog extends AbstractWriter
{
    private static array $records = [];

    /** Every request has a log manager of its own, which creates the writers again */
    public function __construct(array $options = [])
    {
        self::$records = [];
        parent::__construct($options);
    }

    public function writeLog(LogRecord $record): self
    {
        $data = $record->getData();
        self::$records[] = $record->getLevel() . ': ' . strtr($record->getMessage(), [
            '{expression}' => $data['expression'] ?? '',
            '{error}' => $data['error'] ?? '',
        ]);
        return $this;
    }

    public static function take(): array
    {
        $records = self::$records;
        self::$records = [];
        return $records;
    }
}
