CREATE TABLE files (
    id INT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    name VARCHAR(255) NOT NULL,
    content BLOB,
    thumbnail TINYBLOB,
    data LONGBLOB
);
