CREATE TABLE profiles (
    id INT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    user_id INT NOT NULL,
    bio TEXT NULL,
    avatar_url VARCHAR(500) NULL,
    birth_date DATE NULL,
    phone VARCHAR(20) NULL DEFAULT NULL
);
