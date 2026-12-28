<?php

declare(strict_types=1);

namespace TYPO3Tests\RustOracleTasks\Command;

use Symfony\Component\Console\Attribute\AsCommand;
use Symfony\Component\Console\Command\Command;
use Symfony\Component\Console\Input\InputInterface;
use Symfony\Component\Console\Output\OutputInterface;
use TYPO3\CMS\Core\Attribute\AsNonSchedulableCommand;
use TYPO3\CMS\Core\Registry;

#[AsCommand('oracle:forbidden', 'Not for the scheduler')]
#[AsNonSchedulableCommand]
class ForbiddenCommand extends Command
{
    public function __construct(private readonly Registry $registry)
    {
        parent::__construct();
    }

    protected function execute(InputInterface $input, OutputInterface $output): int
    {
        $this->registry->set('rust_oracle_tasks', 'forbidden', true);
        return Command::SUCCESS;
    }
}
