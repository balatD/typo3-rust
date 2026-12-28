CREATE TABLE tx_rustoracleformfrontend_event (
	uid int(11) unsigned NOT NULL auto_increment,
	name varchar(255) DEFAULT '' NOT NULL,
	detail text,
	PRIMARY KEY (uid)
);
